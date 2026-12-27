/* input_map.mm -- keyboard and mouse on the Mac: the keys, pointer capture and its
 * safety, controls.json, the Controls menu and window.
 *
 * InputMapper is in input_core.cpp, the hooks into the game in input_hooks.cpp. */
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include "input_host.h"
#ifndef PORT_KBM_STANDALONE
#include "port_extension.h"
#endif

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <unistd.h>

/* The player let go of the pointer (Left Control or the menu). */
static std::atomic<bool> g_user_released{false};

namespace port_kbm {
namespace {

constexpr uint16_t kVkLeftControl = 59;
constexpr uint16_t kVkEscape      = 53;

/* Mouse button click used to re-capture the cursor is swallowed until release
 * so clicking back into the game window does not throw a punch. */
std::atomic<bool> g_swallow_left_btn{false};

bool host_key_down(uint16_t vk, void*)
{
    return vk < 128 && CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, vk);
}

bool host_mouse_down(uint16_t btn, void*)
{
    if (btn > 4 || g_user_released.load(std::memory_order_relaxed)) return false;   /* a free pointer clicks, it does not punch */
    const bool down = CGEventSourceButtonState(kCGEventSourceStateCombinedSessionState, (CGMouseButton)btn);
    if (btn == 0 && g_swallow_left_btn.load(std::memory_order_relaxed)) {
        if (!down) g_swallow_left_btn.store(false, std::memory_order_relaxed);
        return false;
    }
    return down;
}

}  // namespace

InputSource default_host_source()
{
    InputSource s{};
    s.key_down   = host_key_down;
    s.mouse_down = host_mouse_down;
    s.now_us     = host_now_us;
    return s;
}

namespace {

std::string key_name_special(uint16_t vk)
{
    switch (vk) {
    case 36:  return "Return";
    case 48:  return "Tab";
    case 49:  return "Space";
    case 51:  return "Delete";
    case 53:  return "Esc";
    case 54:  return "Right Cmd";
    case 55:  return "Left Cmd";
    case 56:  return "Left Shift";
    case 57:  return "Caps Lock";
    case 58:  return "Left Option";
    case 59:  return "Left Ctrl";
    case 60:  return "Right Shift";
    case 61:  return "Right Option";
    case 62:  return "Right Ctrl";
    case 63:  return "Fn";
    case 64:  return "F17";
    case 65:  return "Num .";
    case 67:  return "Num *";
    case 69:  return "Num +";
    case 71:  return "Clear";
    case 75:  return "Num /";
    case 76:  return "Num Enter";
    case 78:  return "Num -";
    case 79:  return "F18";
    case 80:  return "F19";
    case 81:  return "Num =";
    case 82:  return "Num 0";
    case 83:  return "Num 1";
    case 84:  return "Num 2";
    case 85:  return "Num 3";
    case 86:  return "Num 4";
    case 87:  return "Num 5";
    case 88:  return "Num 6";
    case 89:  return "Num 7";
    case 90:  return "F20";
    case 91:  return "Num 8";
    case 92:  return "Num 9";
    case 96:  return "F5";
    case 97:  return "F6";
    case 98:  return "F7";
    case 99:  return "F3";
    case 100: return "F8";
    case 101: return "F9";
    case 103: return "F11";
    case 105: return "F13";
    case 106: return "F16";
    case 107: return "F14";
    case 109: return "F10";
    case 111: return "F12";
    case 113: return "F15";
    case 114: return "Help";
    case 115: return "Home";
    case 116: return "Page Up";
    case 117: return "Fwd Del";
    case 118: return "F4";
    case 119: return "End";
    case 120: return "F2";
    case 121: return "Page Down";
    case 122: return "F1";
    case 123: return "Left Arrow";
    case 124: return "Right Arrow";
    case 125: return "Down Arrow";
    case 126: return "Up Arrow";
    default:  return "";
    }
}

std::string layout_key_name(uint16_t vk)          /* main thread only */
{
    if (std::string sp = key_name_special(vk); !sp.empty()) return sp;

    /* Translate physical keycode using the active keyboard layout (AZERTY,
     * QWERTZ, Dvorak, etc.) without mutating dead-key state. */
    std::string out;
    if (TISInputSourceRef src = TISCopyCurrentKeyboardLayoutInputSource()) {
        if (CFDataRef data = (CFDataRef)TISGetInputSourceProperty(src, kTISPropertyUnicodeKeyLayoutData)) {
            const UCKeyboardLayout* layout = (const UCKeyboardLayout*)CFDataGetBytePtr(data);
            if (layout) {
                UInt32 dead = 0;
                UniChar chars[8]{};
                UniCharCount len = 0;
                OSStatus st = UCKeyTranslate(layout, vk, kUCKeyActionDisplay, 0,
                                             LMGetKbdType(), kUCKeyTranslateNoDeadKeysBit,
                                             &dead, 8, &len, chars);
                if (st == noErr && len > 0) {
                    NSString* s = [[NSString alloc] initWithCharacters:chars length:len];
                    s = [s stringByTrimmingCharactersInSet:NSCharacterSet.controlCharacterSet];
                    if (s.length > 0) {
                        NSString* up = [s uppercaseStringWithLocale:NSLocale.currentLocale];
                        if (const char* utf8 = up.UTF8String) out = utf8;
                    }
                }
            }
        }
        CFRelease(src);
    }
    if (!out.empty()) return out;
    char buf[24];
    snprintf(buf, sizeof buf, "Key %u", (unsigned)vk);
    return buf;
}

/* macOS ends an app that asks for the keyboard layout off its main thread, and
 * the prompts are written on the game's. So the main thread keeps the names. */
std::mutex g_names_mu;
std::string g_names[128];
void refresh_key_names()
{
    std::string n[128];
    for (uint16_t k = 0; k < 128; k++) n[k] = layout_key_name(k);
    std::lock_guard<std::mutex> lk(g_names_mu);
    std::swap(g_names, n);
}
}  // namespace

std::string key_name_for_layout(uint16_t vk)
{
    if (vk >= 128) return "Key";
    {
        std::lock_guard<std::mutex> lk(g_names_mu);
        if (!g_names[vk].empty()) return g_names[vk];
    }
    if ([NSThread isMainThread]) return layout_key_name(vk);
    const std::string sp = key_name_special(vk);
    return sp.empty() ? "Key " + std::to_string(vk) : sp;
}

std::string controls_file_path()
{
    if (const char* env = getenv("PORT_CONTROLS_FILE"); env && *env)
        return env;
    @autoreleasepool {
        NSArray<NSString*>* dirs = NSSearchPathForDirectoriesInDomains(NSLibraryDirectory, NSUserDomainMask, YES);
        NSString* lib = dirs.count ? dirs[0] : NSHomeDirectory();
        NSString* p = [lib stringByAppendingPathComponent:@"Application Support/Shattered Dimensions/controls.json"];
        return p.fileSystemRepresentation;
    }
}

/* ---- JSON persistence --------------------------------------------------- */

static id binding_to_json(Binding b)
{
    switch (b.kind) {
    case BindKind::Key:         return @{ @"type": @"key",   @"code": @(b.code) };
    case BindKind::MouseButton: return @{ @"type": @"mouse", @"code": @(b.code) };
    case BindKind::MouseWheel:  return @{ @"type": @"wheel", @"code": @(b.code) };
    case BindKind::None:        return NSNull.null;
    }
    return NSNull.null;
}

static bool binding_from_json(id obj, Binding& out)
{
    out = {};
    if (!obj || obj == NSNull.null) return true;
    if (![obj isKindOfClass:[NSDictionary class]]) return false;
    NSDictionary* d = (NSDictionary*)obj;
    id t = d[@"type"];
    if (![t isKindOfClass:[NSString class]]) return false;
    NSString* ts = (NSString*)t;
    if ([ts isEqualToString:@"none"]) return true;
    id c = d[@"code"];
    if (![c isKindOfClass:[NSNumber class]]) return false;
    const long v = [(NSNumber*)c longValue];
    if ([ts isEqualToString:@"key"]) {
        if (v < 0 || v > 127) return false;
        out = Binding::key((uint16_t)v);
        return true;
    }
    if ([ts isEqualToString:@"mouse"]) {
        if (v < 0 || v > 4) return false;
        out = Binding::mouse((uint16_t)v);
        return true;
    }
    if ([ts isEqualToString:@"wheel"]) {
        if (v < 0 || v > 1) return false;
        out = Binding::wheel((uint16_t)v);
        return true;
    }
    return false;
}

bool InputMapper::save(const std::string& path) const
{
    const Config c = config();
    @autoreleasepool {
        NSMutableDictionary* bdict = [NSMutableDictionary dictionaryWithCapacity:kActionCount];
        for (int i = 0; i < kActionCount; i++) {
            NSString* key = @(action_info((Action)i).json_key);
            bdict[key] = @[ binding_to_json(c.bindings[i][0]), binding_to_json(c.bindings[i][1]) ];
        }
        NSDictionary* root = @{
            @"version": @1,
            @"mouse_sensitivity": @(std::round(c.mouse_sensitivity * 1000.0) / 1000.0),
            @"invert_y": @(c.invert_y),
            @"bindings": bdict,
        };
        NSError* err = nil;
        NSData* data = [NSJSONSerialization dataWithJSONObject:root
                                                       options:NSJSONWritingPrettyPrinted | NSJSONWritingSortedKeys
                                                         error:&err];
        if (!data || err) return false;

        NSString* nspath = [NSString stringWithUTF8String:path.c_str()];
        NSString* dir = [nspath stringByDeletingLastPathComponent];
        if (dir.length) {
            [NSFileManager.defaultManager createDirectoryAtPath:dir
                                    withIntermediateDirectories:YES
                                                     attributes:nil
                                                          error:nil];
        }
        NSString* tmp = [nspath stringByAppendingString:@".tmp"];
        if (![data writeToFile:tmp atomically:NO]) return false;
        if (rename(tmp.fileSystemRepresentation, nspath.fileSystemRepresentation) != 0) {
            unlink(tmp.fileSystemRepresentation);
            return false;
        }
        return true;
    }
}

bool InputMapper::load(const std::string& path)
{
    @autoreleasepool {
        NSString* nspath = [NSString stringWithUTF8String:path.c_str()];
        NSData* data = [NSData dataWithContentsOfFile:nspath];
        if (!data) { reset_defaults(); return false; }
        NSError* err = nil;
        id obj = [NSJSONSerialization JSONObjectWithData:data options:0 error:&err];
        if (err || ![obj isKindOfClass:[NSDictionary class]]) {
            fprintf(stderr, "[kbm] corrupt controls file %s; using defaults\n", path.c_str());
            reset_defaults();
            return false;
        }
        NSDictionary* root = (NSDictionary*)obj;
        Config c = default_config();
        if (id s = root[@"mouse_sensitivity"]; [s isKindOfClass:[NSNumber class]]) {
            double v = [(NSNumber*)s doubleValue];
            if (std::isfinite(v)) c.mouse_sensitivity = (float)std::clamp(v, 0.1, 3.0);
        }
        if (id inv = root[@"invert_y"]; [inv isKindOfClass:[NSNumber class]]) {
            c.invert_y = [(NSNumber*)inv boolValue];
        }
        if (id bd = root[@"bindings"]; [bd isKindOfClass:[NSDictionary class]]) {
            NSDictionary* bdict = (NSDictionary*)bd;
            for (int i = 0; i < kActionCount; i++) {
                id arr = bdict[@(action_info((Action)i).json_key)];
                if (![arr isKindOfClass:[NSArray class]]) continue;
                NSArray* a = (NSArray*)arr;
                Binding b0{}, b1{};
                const bool ok0 = (a.count >= 1) ? binding_from_json(a[0], b0) : true;
                const bool ok1 = (a.count >= 2) ? binding_from_json(a[1], b1) : true;
                if (ok0 && ok1) {
                    c.bindings[i][0] = b0;
                    c.bindings[i][1] = b1;
                }
            }
        }
        set_config(c);
        return true;
    }
}

}  // namespace port_kbm

/* =========================================================================
 * Pointer capture safety & native AppKit Controls window
 * ========================================================================= */
namespace {

std::atomic<bool> g_pointer_captured{false};
std::atomic<bool> g_controls_open{false};
std::atomic<bool> g_capturing_bind{false};
std::atomic<bool> g_headless{false};
#ifndef PORT_KBM_STANDALONE
std::atomic<bool> g_menu_tracking{false};
#endif

void pointer_release_now()
{
    if (g_headless.load(std::memory_order_relaxed)) return;
    if (g_pointer_captured.exchange(false, std::memory_order_acq_rel)) {
        CGAssociateMouseAndMouseCursorPosition(true);
        if ([NSThread isMainThread]) [NSCursor unhide];
        else dispatch_async(dispatch_get_main_queue(), ^{ [NSCursor unhide]; });
    }
}

#ifndef PORT_KBM_STANDALONE
/* No signal handlers: the runtime recovers from some SIGSEGV/SIGBUS itself and
 * needs the fault address, which a handler that re-raises loses. The window
 * server gives the pointer back when a process dies. */
void install_exit_release()
{
    static std::atomic<bool> done{false};
    if (done.exchange(true)) return;
    std::atexit([] {
        if (g_pointer_captured.exchange(false, std::memory_order_acq_rel))
            CGAssociateMouseAndMouseCursorPosition(true);
    });
}
#endif

}  // namespace

/* ---- Controls window (AppKit) ------------------------------------------- */

@interface PortControlsFlippedView : NSView
@property (nonatomic, strong) NSColor* bgColor;
@end
@implementation PortControlsFlippedView
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirtyRect
{
    if (self.bgColor) {
        [self.bgColor setFill];
        NSRectFill(dirtyRect);
    }
}
@end

@interface PortControlsController : NSObject <NSWindowDelegate>
- (void)showWindow;
- (NSWindow*)ensureWindow;
- (void)refreshUI;
- (void)setSampleConflictForPreview;
@end

@implementation PortControlsController {
    NSWindow*    _win;
    NSSlider*    _sensSlider;
    NSTextField* _sensLabel;
    NSButton*    _invertCheck;
    NSTextField* _bannerLabel;
    NSButton*    _replaceBtn;
    NSButton*    _keepBothBtn;
    NSButton*    _cancelConflictBtn;
    NSView*      _bannerBox;
    NSButton*    _slotBtns[port_kbm::kActionCount][port_kbm::kSlotsPerAction];
    NSButton*    _clearBtns[port_kbm::kActionCount][port_kbm::kSlotsPerAction];

    /* Active binding capture state */
    BOOL                _capturing;
    port_kbm::Action    _capAction;
    int                 _capSlot;
    bool                _capInitialKeys[128];
    NSTimer*            _capTimer;
    id                  _capMouseMonitor;

    /* Pending conflict awaiting Replace / Keep Both / Cancel */
    BOOL                _hasConflict;
    port_kbm::Action    _confAction;
    int                 _confSlot;
    port_kbm::Binding   _confBinding;
}

- (NSWindow*)ensureWindow
{
    if (_win) return _win;

    const CGFloat W = 680.0, H = 740.0;
    NSRect frame = NSMakeRect(0, 0, W, H);
    _win = [[NSWindow alloc]
        initWithContentRect:frame
                  styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable)
                    backing:NSBackingStoreBuffered
                      defer:NO];
    _win.title = @"Controls — Spider-Man: Shattered Dimensions";
    _win.releasedWhenClosed = NO;
    _win.minSize = NSMakeSize(620, 520);
    _win.delegate = self;

    PortControlsFlippedView* root = [[PortControlsFlippedView alloc] initWithFrame:frame];
    root.bgColor = NSColor.windowBackgroundColor;
    root.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    _win.contentView = root;

    CGFloat y = 14.0;
    const CGFloat pad = 18.0;
    const CGFloat innerW = W - pad * 2;

    /* Header */
    NSTextField* title = [NSTextField labelWithString:@"Keyboard & Mouse Controls"];
    title.font = [NSFont boldSystemFontOfSize:16.0];
    title.frame = NSMakeRect(pad, y, innerW, 22);
    [root addSubview:title];
    y += 24.0;

    NSTextField* hint = [NSTextField wrappingLabelWithString:
        @"Click a binding button, then press a key, modifier, mouse button, or scroll wheel (Esc cancels). "
        @"Tap Left Control while playing to release or lock the mouse cursor."];
    hint.font = [NSFont systemFontOfSize:11.5];
    hint.textColor = NSColor.secondaryLabelColor;
    hint.frame = NSMakeRect(pad, y, innerW, 30);
    hint.autoresizingMask = NSViewWidthSizable;
    [root addSubview:hint];
    y += 36.0;

    /* Mouse settings strip */
    NSBox* mouseBox = [[NSBox alloc] initWithFrame:NSMakeRect(pad, y, innerW, 56)];
    mouseBox.boxType = NSBoxCustom;
    mouseBox.cornerRadius = 6.0;
    mouseBox.borderWidth = 1.0;
    mouseBox.borderColor = [NSColor separatorColor];
    mouseBox.fillColor = [NSColor controlBackgroundColor];
    mouseBox.autoresizingMask = NSViewWidthSizable;

    NSView* mc = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(0, 0, innerW, 56)];
    mc.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    mouseBox.contentView = mc;

    NSTextField* sLbl = [NSTextField labelWithString:@"Mouse Sensitivity:"];
    sLbl.font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightMedium];
    sLbl.frame = NSMakeRect(12, 18, 122, 20);
    [mc addSubview:sLbl];

    _sensSlider = [NSSlider sliderWithValue:1.0 minValue:0.1 maxValue:3.0 target:self action:@selector(sensitivityChanged:)];
    _sensSlider.continuous = YES;
    _sensSlider.frame = NSMakeRect(136, 17, 220, 22);
    [mc addSubview:_sensSlider];

    _sensLabel = [NSTextField labelWithString:@"1.00×"];
    _sensLabel.font = [NSFont monospacedDigitSystemFontOfSize:12.5 weight:NSFontWeightMedium];
    _sensLabel.frame = NSMakeRect(366, 18, 56, 20);
    [mc addSubview:_sensLabel];

    _invertCheck = [NSButton checkboxWithTitle:@"Invert Mouse Y-Axis" target:self action:@selector(invertChanged:)];
    _invertCheck.font = [NSFont systemFontOfSize:12.5];
    _invertCheck.frame = NSMakeRect(innerW - 180, 17, 168, 22);
    _invertCheck.autoresizingMask = NSViewMinXMargin;
    [mc addSubview:_invertCheck];

    [root addSubview:mouseBox];
    y += 66.0;

    /* Status / Conflict / Warning banner */
    _bannerBox = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(pad, y, innerW, 34)];
    _bannerBox.wantsLayer = YES;
    _bannerBox.layer.cornerRadius = 5.0;
    _bannerBox.layer.backgroundColor = [[NSColor quaternaryLabelColor] colorWithAlphaComponent:0.14].CGColor;
    _bannerBox.autoresizingMask = NSViewWidthSizable;

    _bannerLabel = [NSTextField labelWithString:@"Changes apply immediately and save to controls.json."];
    _bannerLabel.font = [NSFont systemFontOfSize:11.5];
    _bannerLabel.textColor = NSColor.secondaryLabelColor;
    _bannerLabel.lineBreakMode = NSLineBreakByTruncatingTail;
    _bannerLabel.frame = NSMakeRect(10, 9, innerW - 20, 18);
    _bannerLabel.autoresizingMask = NSViewWidthSizable;
    [_bannerBox addSubview:_bannerLabel];

    _replaceBtn = [NSButton buttonWithTitle:@"Replace" target:self action:@selector(conflictReplace:)];
    _replaceBtn.bezelStyle = NSBezelStyleRounded;
    _replaceBtn.controlSize = NSControlSizeSmall;
    _replaceBtn.frame = NSMakeRect(innerW - 226, 6, 70, 22);
    _replaceBtn.autoresizingMask = NSViewMinXMargin;
    _replaceBtn.hidden = YES;
    [_bannerBox addSubview:_replaceBtn];

    _keepBothBtn = [NSButton buttonWithTitle:@"Keep Both" target:self action:@selector(conflictKeepBoth:)];
    _keepBothBtn.bezelStyle = NSBezelStyleRounded;
    _keepBothBtn.controlSize = NSControlSizeSmall;
    _keepBothBtn.frame = NSMakeRect(innerW - 152, 6, 78, 22);
    _keepBothBtn.autoresizingMask = NSViewMinXMargin;
    _keepBothBtn.hidden = YES;
    [_bannerBox addSubview:_keepBothBtn];

    _cancelConflictBtn = [NSButton buttonWithTitle:@"Cancel" target:self action:@selector(conflictCancel:)];
    _cancelConflictBtn.bezelStyle = NSBezelStyleRounded;
    _cancelConflictBtn.controlSize = NSControlSizeSmall;
    _cancelConflictBtn.frame = NSMakeRect(innerW - 70, 6, 62, 22);
    _cancelConflictBtn.autoresizingMask = NSViewMinXMargin;
    _cancelConflictBtn.hidden = YES;
    [_bannerBox addSubview:_cancelConflictBtn];

    [root addSubview:_bannerBox];
    y += 42.0;

    /* Column header row */
    const CGFloat colPrimX = innerW - 314;
    const CGFloat colSecX  = innerW - 158;
    NSTextField* hAct = [NSTextField labelWithString:@"ACTION"];
    hAct.font = [NSFont systemFontOfSize:10.5 weight:NSFontWeightSemibold];
    hAct.textColor = NSColor.secondaryLabelColor;
    hAct.frame = NSMakeRect(pad + 10, y, 220, 16);
    [root addSubview:hAct];

    NSTextField* hP = [NSTextField labelWithString:@"PRIMARY"];
    hP.font = [NSFont systemFontOfSize:10.5 weight:NSFontWeightSemibold];
    hP.textColor = NSColor.secondaryLabelColor;
    hP.frame = NSMakeRect(pad + colPrimX, y, 120, 16);
    hP.autoresizingMask = NSViewMinXMargin;
    [root addSubview:hP];

    NSTextField* hS = [NSTextField labelWithString:@"SECONDARY"];
    hS.font = [NSFont systemFontOfSize:10.5 weight:NSFontWeightSemibold];
    hS.textColor = NSColor.secondaryLabelColor;
    hS.frame = NSMakeRect(pad + colSecX, y, 120, 16);
    hS.autoresizingMask = NSViewMinXMargin;
    [root addSubview:hS];
    y += 20.0;

    /* Scrollable binding rows */
    const CGFloat footerH = 48.0;
    const CGFloat scrollH = H - y - footerH;
    NSScrollView* scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(pad, y, innerW, scrollH)];
    scroll.hasVerticalScroller = YES;
    scroll.borderType = NSBezelBorder;
    scroll.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;

    const CGFloat docW = innerW - 18;
    const CGFloat rowH = 38.0;
    const CGFloat secH = 26.0;
    CGFloat docY = 4.0;
    const char* lastSec = nullptr;
    for (int i = 0; i < port_kbm::kActionCount; i++) {
        const auto& info = port_kbm::action_info(static_cast<port_kbm::Action>(i));
        if (!lastSec || strcmp(lastSec, info.section) != 0) { docY += secH; lastSec = info.section; }
        docY += rowH;
    }
    docY += 6.0;

    PortControlsFlippedView* doc = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(0, 0, docW, docY)];
    doc.autoresizingMask = NSViewWidthSizable;

    CGFloat ry = 4.0;
    lastSec = nullptr;
    for (int i = 0; i < port_kbm::kActionCount; i++) {
        const auto& info = port_kbm::action_info(static_cast<port_kbm::Action>(i));
        if (!lastSec || strcmp(lastSec, info.section) != 0) {
            lastSec = info.section;
            NSTextField* sh = [NSTextField labelWithString:@(info.section)];
            sh.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightBold];
            sh.textColor = NSColor.controlAccentColor;
            sh.frame = NSMakeRect(10, ry + 6, docW - 20, 16);
            [doc addSubview:sh];
            ry += secH;
        }

        NSView* row = [[PortControlsFlippedView alloc] initWithFrame:NSMakeRect(0, ry, docW, rowH)];
        row.autoresizingMask = NSViewWidthSizable;
        if (i % 2 == 1) {
            row.wantsLayer = YES;
            row.layer.backgroundColor = [[NSColor labelColor] colorWithAlphaComponent:0.035].CGColor;
        }

        NSTextField* nameLbl = [NSTextField labelWithString:@(info.name)];
        nameLbl.font = [NSFont systemFontOfSize:13.0 weight:NSFontWeightMedium];
        nameLbl.frame = NSMakeRect(10, 4, 290, 17);
        [row addSubview:nameLbl];

        NSTextField* ps3Lbl = [NSTextField labelWithString:@(info.ps3_label)];
        ps3Lbl.font = [NSFont systemFontOfSize:10.5];
        ps3Lbl.textColor = NSColor.secondaryLabelColor;
        ps3Lbl.frame = NSMakeRect(10, 21, 290, 14);
        [row addSubview:ps3Lbl];

        const CGFloat bx[2] = { docW - 306, docW - 150 };
        for (int s = 0; s < port_kbm::kSlotsPerAction; s++) {
            NSButton* b = [NSButton buttonWithTitle:@"—" target:self action:@selector(beginCapture:)];
            b.bezelStyle = NSBezelStyleRounded;
            b.font = [NSFont systemFontOfSize:12.0];
            b.frame = NSMakeRect(bx[s], 7, 118, 24);
            b.autoresizingMask = NSViewMinXMargin;
            b.tag = i * 4 + s;
            [row addSubview:b];
            _slotBtns[i][s] = b;

            NSButton* cl = [NSButton buttonWithTitle:@"×" target:self action:@selector(clearSlot:)];
            cl.bezelStyle = NSBezelStyleRounded;
            cl.font = [NSFont systemFontOfSize:12.0];
            cl.toolTip = @"Clear binding";
            cl.frame = NSMakeRect(bx[s] + 120, 7, 24, 24);
            cl.autoresizingMask = NSViewMinXMargin;
            cl.tag = i * 4 + s;
            [row addSubview:cl];
            _clearBtns[i][s] = cl;
        }

        [doc addSubview:row];
        ry += rowH;
    }

    scroll.documentView = doc;
    [doc scrollPoint:NSMakePoint(0, 0)];
    [root addSubview:scroll];

    /* Footer */
    const CGFloat fy = H - 38.0;
    NSButton* resetBtn = [NSButton buttonWithTitle:@"Reset to Defaults" target:self action:@selector(resetDefaults:)];
    resetBtn.bezelStyle = NSBezelStyleRounded;
    resetBtn.frame = NSMakeRect(pad, fy, 142, 26);
    resetBtn.autoresizingMask = NSViewMinYMargin;
    [root addSubview:resetBtn];

    NSButton* doneBtn = [NSButton buttonWithTitle:@"Done" target:self action:@selector(closeControls:)];
    doneBtn.bezelStyle = NSBezelStyleRounded;
    doneBtn.keyEquivalent = @"\r";
    doneBtn.frame = NSMakeRect(W - pad - 86, fy, 86, 26);
    doneBtn.autoresizingMask = NSViewMinXMargin | NSViewMinYMargin;
    [root addSubview:doneBtn];

    [_win center];
    [self refreshUI];
    return _win;
}

- (void)showWindow
{
    NSWindow* w = [self ensureWindow];
    g_controls_open.store(true, std::memory_order_release);
    port_kbm::global_mapper().set_suppressed(true);
    pointer_release_now();
    [self refreshUI];
    [w makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
}

- (void)windowWillClose:(NSNotification*)note
{
    (void)note;
    [self stopCapture];
    _hasConflict = NO;
    g_controls_open.store(false, std::memory_order_release);
    port_kbm::global_mapper().set_suppressed(false);
}

- (void)closeControls:(id)sender
{
    (void)sender;
    [_win close];
}

- (void)setBanner:(NSString*)text accent:(BOOL)accent warning:(BOOL)warning conflictButtons:(BOOL)showButtons
{
    _bannerLabel.stringValue = text ?: @"";
    _replaceBtn.hidden = !showButtons;
    _keepBothBtn.hidden = !showButtons;
    _cancelConflictBtn.hidden = !showButtons;

    const CGFloat innerW = _bannerBox.bounds.size.width;
    const CGFloat lblW = showButtons ? std::max((CGFloat)120.0, innerW - 244.0) : (innerW - 20.0);
    _bannerLabel.frame = NSMakeRect(10, 9, lblW, 18);

    if (warning) {
        _bannerLabel.textColor = [NSColor systemOrangeColor];
        _bannerBox.layer.backgroundColor = [[NSColor systemOrangeColor] colorWithAlphaComponent:0.15].CGColor;
    } else if (accent) {
        _bannerLabel.textColor = [NSColor controlAccentColor];
        _bannerBox.layer.backgroundColor = [[NSColor controlAccentColor] colorWithAlphaComponent:0.14].CGColor;
    } else {
        _bannerLabel.textColor = NSColor.secondaryLabelColor;
        _bannerBox.layer.backgroundColor = [[NSColor quaternaryLabelColor] colorWithAlphaComponent:0.14].CGColor;
    }
}

- (void)refreshUI
{
    auto& m = port_kbm::global_mapper();
    const auto cfg = m.config();
    _sensSlider.doubleValue = cfg.mouse_sensitivity;
    _sensLabel.stringValue = [NSString stringWithFormat:@"%.2f×", cfg.mouse_sensitivity];
    _invertCheck.state = cfg.invert_y ? NSControlStateValueOn : NSControlStateValueOff;

    for (int i = 0; i < port_kbm::kActionCount; i++) {
        const auto act = static_cast<port_kbm::Action>(i);
        for (int s = 0; s < port_kbm::kSlotsPerAction; s++) {
            NSButton* b = _slotBtns[i][s];
            const auto bind = cfg.bindings[i][s];
            if (_capturing && _capAction == act && _capSlot == s) {
                b.title = @"Press key…";
                b.contentTintColor = [NSColor controlAccentColor];
            } else {
                const std::string label = port_kbm::binding_display_name(bind);
                const bool dup = !bind.empty() && !m.find_conflicts(act, bind).empty();
                const bool cheat = port_kbm::cheat_key_warning(bind) != nullptr;
                b.title = (dup || cheat)
                    ? [NSString stringWithFormat:@"! %s", label.c_str()]
                    : @(label.c_str());
                b.contentTintColor = (dup || cheat) ? [NSColor systemOrangeColor] : nil;
                if (dup)        b.toolTip = @"Conflicts with another action";
                else if (cheat) b.toolTip = [NSString stringWithFormat:@"Also used by Cheats menu: %s", port_kbm::cheat_key_warning(bind)];
                else            b.toolTip = nil;
            }
            _clearBtns[i][s].enabled = !_capturing && !bind.empty();
        }
    }
}

- (void)sensitivityChanged:(id)sender
{
    (void)sender;
    auto& m = port_kbm::global_mapper();
    m.set_sensitivity((float)_sensSlider.doubleValue);
    _sensLabel.stringValue = [NSString stringWithFormat:@"%.2f×", m.sensitivity()];
    m.save(port_kbm::controls_file_path());
}

- (void)invertChanged:(id)sender
{
    (void)sender;
    auto& m = port_kbm::global_mapper();
    m.set_invert_y(_invertCheck.state == NSControlStateValueOn);
    m.save(port_kbm::controls_file_path());
}

- (void)clearSlot:(id)sender
{
    [self stopCapture];
    _hasConflict = NO;
    const NSInteger tag = [(NSButton*)sender tag];
    const auto act = static_cast<port_kbm::Action>(tag / 4);
    const int slot = (int)(tag % 4);
    auto& m = port_kbm::global_mapper();
    m.clear_binding(act, slot);
    m.save(port_kbm::controls_file_path());
    [self setBanner:@"Binding cleared." accent:NO warning:NO conflictButtons:NO];
    [self refreshUI];
}

- (void)resetDefaults:(id)sender
{
    (void)sender;
    [self stopCapture];
    _hasConflict = NO;
    auto& m = port_kbm::global_mapper();
    m.reset_defaults();
    m.save(port_kbm::controls_file_path());
    [self setBanner:@"Controls reset to defaults." accent:NO warning:NO conflictButtons:NO];
    [self refreshUI];
}

- (void)stopCapture
{
    _capturing = NO;
    g_capturing_bind.store(false, std::memory_order_release);
    if (_capTimer) { [_capTimer invalidate]; _capTimer = nil; }
    if (_capMouseMonitor) { [NSEvent removeMonitor:_capMouseMonitor]; _capMouseMonitor = nil; }
}

- (void)proposeBinding:(port_kbm::Binding)b
{
    [self stopCapture];
    auto& m = port_kbm::global_mapper();
    const auto conflicts = m.find_conflicts(_capAction, b);
    if (!conflicts.empty()) {
        _hasConflict = YES;
        _confAction  = _capAction;
        _confSlot    = _capSlot;
        _confBinding = b;
        const auto& other = port_kbm::action_info(conflicts[0].action);
        const std::string bname = port_kbm::binding_display_name(b);
        NSString* msg = [NSString stringWithFormat:@"'%s' is already bound to %s.", bname.c_str(), other.name];
        [self setBanner:msg accent:NO warning:YES conflictButtons:YES];
        [self refreshUI];
        return;
    }

    _hasConflict = NO;
    m.set_binding(_capAction, _capSlot, b);
    m.save(port_kbm::controls_file_path());
    [self reportPostBindWarning:b];
    [self refreshUI];
}

- (void)reportPostBindWarning:(port_kbm::Binding)b
{
    if (const char* cw = port_kbm::cheat_key_warning(b)) {
        NSString* msg = [NSString stringWithFormat:@"Warning: also used by Cheats menu — %s.", cw];
        [self setBanner:msg accent:NO warning:YES conflictButtons:NO];
    } else if (b.kind == port_kbm::BindKind::Key && b.code == port_kbm::kVkLeftControl) {
        [self setBanner:@"Note: Left Ctrl bound; use Cmd+Tab or Controls menu to release cursor."
                 accent:NO warning:YES conflictButtons:NO];
    } else {
        const std::string bname = port_kbm::binding_display_name(b);
        const auto& info = port_kbm::action_info(_capAction);
        NSString* msg = [NSString stringWithFormat:@"Bound %s to '%s'.", info.name, bname.c_str()];
        [self setBanner:msg accent:NO warning:NO conflictButtons:NO];
    }
}

- (void)conflictReplace:(id)sender
{
    (void)sender;
    if (!_hasConflict) return;
    auto& m = port_kbm::global_mapper();
    m.assign_replacing_conflicts(_confAction, _confSlot, _confBinding);
    m.save(port_kbm::controls_file_path());
    _hasConflict = NO;
    _capAction = _confAction;
    [self reportPostBindWarning:_confBinding];
    [self refreshUI];
}

- (void)conflictKeepBoth:(id)sender
{
    (void)sender;
    if (!_hasConflict) return;
    auto& m = port_kbm::global_mapper();
    m.set_binding(_confAction, _confSlot, _confBinding);
    m.save(port_kbm::controls_file_path());
    _hasConflict = NO;
    _capAction = _confAction;
    [self reportPostBindWarning:_confBinding];
    [self refreshUI];
}

- (void)conflictCancel:(id)sender
{
    (void)sender;
    _hasConflict = NO;
    [self setBanner:@"Rebind cancelled." accent:NO warning:NO conflictButtons:NO];
    [self refreshUI];
}

- (void)beginCapture:(id)sender
{
    [self stopCapture];
    _hasConflict = NO;
    const NSInteger tag = [(NSButton*)sender tag];
    _capAction = static_cast<port_kbm::Action>(tag / 4);
    _capSlot   = (int)(tag % 4);
    _capturing = YES;
    g_capturing_bind.store(true, std::memory_order_release);

    /* Snapshot currently held keys so releasing an already-down key is ignored. */
    for (uint16_t k = 0; k < 128; k++)
        _capInitialKeys[k] = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, k);

    const auto& info = port_kbm::action_info(_capAction);
    NSString* msg = [NSString stringWithFormat:@"Listening for %s (%s) — press a key, mouse button, or scroll wheel (Esc to cancel).",
                     info.name, _capSlot == 0 ? "Primary" : "Secondary"];
    [self setBanner:msg accent:YES warning:NO conflictButtons:NO];
    [self refreshUI];

    /* Poll CGEventSourceKeyState because rsx_metal_backend's pump_messages_impl
     * discards NSEventTypeKeyDown/KeyUp before [NSApp sendEvent:]. This also
     * catches standalone modifier keys (Left/Right Shift, Option, Ctrl, Cmd). */
    __weak PortControlsController* weakSelf = self;
    _capTimer = [NSTimer timerWithTimeInterval:0.016 repeats:YES block:^(NSTimer* t) {
        (void)t;
        PortControlsController* s = weakSelf;
        if (!s || !s->_capturing) return;
        for (uint16_t k = 0; k < 128; k++) {
            const bool down = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, k);
            if (down && !s->_capInitialKeys[k]) {
                if (k == port_kbm::kVkEscape) {
                    [s stopCapture];
                    [s setBanner:@"Rebind cancelled." accent:NO warning:NO conflictButtons:NO];
                    [s refreshUI];
                } else {
                    [s proposeBinding:port_kbm::Binding::key(k)];
                }
                return;
            }
            if (!down) s->_capInitialKeys[k] = false;
        }
    }];
    [[NSRunLoop mainRunLoop] addTimer:_capTimer forMode:NSRunLoopCommonModes];

    /* Mouse buttons and scroll wheel ARE forwarded by pump_messages_impl. */
    const NSEventMask mask = NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown |
                             NSEventMaskOtherMouseDown | NSEventMaskScrollWheel;
    _capMouseMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent*(NSEvent* ev) {
        PortControlsController* s = weakSelf;
        if (!s || !s->_capturing) return ev;
        if (ev.window != s->_win) {
            [s stopCapture];
            [s setBanner:@"Rebind cancelled." accent:NO warning:NO conflictButtons:NO];
            [s refreshUI];
            return ev;
        }
        if (ev.type == NSEventTypeScrollWheel) {
            if (std::fabs(ev.scrollingDeltaY) > 0.1) {
                [s proposeBinding:port_kbm::Binding::wheel(ev.scrollingDeltaY > 0 ? 0 : 1)];
                return nil;
            }
            return ev;
        }
        const NSInteger bn = ev.buttonNumber;
        if (bn >= 0 && bn <= 4) {
            [s proposeBinding:port_kbm::Binding::mouse((uint16_t)bn)];
            return nil;
        }
        return ev;
    }];
}

- (void)setSampleConflictForPreview
{
    _hasConflict = YES;
    _confAction  = port_kbm::Action::R2;
    _confSlot    = 1;
    _confBinding = port_kbm::Binding::key(49);
    [self setBanner:@"'Space' is already bound to Jump." accent:NO warning:YES conflictButtons:YES];
    [self refreshUI];
}

@end

static PortControlsController* g_controls_ctrl = nil;

bool port_kbm::render_controls_window_png(const char* png_path, bool show_sample_conflict)
{
    if (!png_path || !*png_path) return false;
    @autoreleasepool {
        [NSApplication sharedApplication];
        PortControlsController* ctrl = [PortControlsController new];
        NSWindow* w = [ctrl ensureWindow];
        if (show_sample_conflict) [ctrl setSampleConflictForPreview];
        NSView* v = w.contentView;
        __block NSBitmapImageRep* rep = nil;
        [w.effectiveAppearance performAsCurrentDrawingAppearance:^{
            [v layoutSubtreeIfNeeded];
            rep = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
            if (rep) [v cacheDisplayInRect:v.bounds toBitmapImageRep:rep];
        }];
        if (!rep) return false;
        NSData* png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (!png) return false;
        return [png writeToFile:@(png_path) atomically:YES];
    }
}

/* =========================================================================
 * Runtime integration (full game build only; omitted in standalone tests)
 * ========================================================================= */
#ifndef PORT_KBM_STANDALONE

bool port_kbm::host_focused()
{
    return NSApp && NSApp.active && !g_controls_open.load(std::memory_order_relaxed) &&
           !g_menu_tracking.load(std::memory_order_relaxed);
}
void port_kbm::host_release_pointer() { pointer_release_now(); }

/* For cheats.mm: keys belong to the Controls window now. */
extern "C" bool port_kbm_busy(void) { return g_controls_open.load(std::memory_order_relaxed); }

@interface PortControlsMenuTarget : NSObject <NSMenuItemValidation>
@end
@implementation PortControlsMenuTarget
- (void)openControls:(id)sender
{
    (void)sender;
    if (!g_controls_ctrl) g_controls_ctrl = [PortControlsController new];
    [g_controls_ctrl showWindow];
}
- (void)togglePointerRelease:(id)sender
{
    (void)sender;
    const bool rel = !g_user_released.load(std::memory_order_relaxed);
    g_user_released.store(rel, std::memory_order_relaxed);
    if (rel) pointer_release_now();
}
- (BOOL)validateMenuItem:(NSMenuItem*)item
{
    if (item.action == @selector(togglePointerRelease:)) {
        item.state = g_user_released.load(std::memory_order_relaxed)
            ? NSControlStateValueOn : NSControlStateValueOff;
    }
    return YES;
}
@end

namespace {

/* ---- Main-thread AppKit menu, mouse event monitor & pointer capture ----- */
bool should_capture_pointer_on_main()
{
    if (g_headless.load(std::memory_order_relaxed)) return false;
    if (port_kbm::hook_state().injected.load(std::memory_order_relaxed)) return false;      /* a test copy never takes the real pointer */
    if (port_kbm::hook_state().no_keyboard.load(std::memory_order_relaxed)) return false;
    if (g_controls_open.load(std::memory_order_relaxed)) return false;
    if (g_menu_tracking.load(std::memory_order_relaxed)) return false;
    if (g_capturing_bind.load(std::memory_order_relaxed)) return false;
    if (g_user_released.load(std::memory_order_relaxed)) return false;
    if (!NSApp || !NSApp.active || NSApp.modalWindow != nil) return false;

    NSWindow* kw = NSApp.keyWindow;
    if (!kw || !kw.visible || kw.miniaturized) return false;
    if (g_controls_ctrl && kw == [g_controls_ctrl ensureWindow]) return false;
    if ([kw isKindOfClass:[NSPanel class]]) return false;

    /* Release immediately when Command is held (Cmd+Tab, Cmd+Q, Cmd+Ctrl+F). */
    const CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
    if (flags & kCGEventFlagMaskCommand) return false;

    /* Do not capture while a physical controller is the active device. */
    if (port_kbm::global_mapper().last_device() == port_kbm::InputDevice::Controller)
        return false;
    const uint64_t last_kbm = port_kbm::hook_state().last_pad_poll_us.load(std::memory_order_relaxed);
    if (!port_kbm::hook_state().native_actions.load(std::memory_order_relaxed) &&
        last_kbm > 0 && port_kbm::host_now_us(nullptr) - last_kbm > 500000)
        return false;

    return true;
}

void update_pointer_capture_on_main()
{
    if (g_headless.load(std::memory_order_relaxed)) return;
    const bool want = should_capture_pointer_on_main();
    const bool have = g_pointer_captured.load(std::memory_order_relaxed);
    if (want == have) return;

    if (want) {
        NSWindow* kw = NSApp.keyWindow;
        if (kw && NSScreen.screens.count > 0) {
            const NSRect r = kw.frame;
            const CGFloat mainH = NSScreen.screens[0].frame.size.height;
            const CGPoint center = CGPointMake(NSMidX(r), mainH - NSMidY(r));
            CGWarpMouseCursorPosition(center);
        }
        /* off by default, and without it only drags report movement */
        kw.acceptsMouseMovedEvents = YES;
        CGAssociateMouseAndMouseCursorPosition(false);
        [NSCursor hide];
        g_pointer_captured.store(true, std::memory_order_release);
    } else {
        pointer_release_now();
    }
}

void install_ui_and_monitors_on_main()
{
    static bool installed = false;
    if (installed) return;
    installed = true;

    /* Menu bar item (self-contained: does not touch app_setup.mm or cheats.mm). */
    static PortControlsMenuTarget* target = [PortControlsMenuTarget new];
    NSMenu* menu = [[NSMenu alloc] initWithTitle:@"Controls"];
    NSMenuItem* openItem = [menu addItemWithTitle:@"Controls…" action:@selector(openControls:) keyEquivalent:@""];
    openItem.target = target;
    [menu addItem:NSMenuItem.separatorItem];
    NSMenuItem* relItem = [menu addItemWithTitle:@"Release Mouse Cursor   [Left Ctrl]"
                                          action:@selector(togglePointerRelease:)
                                   keyEquivalent:@""];
    relItem.target = target;
    NSMenuItem* top = [[NSMenuItem alloc] initWithTitle:@"Controls" action:nil keyEquivalent:@""];
    top.submenu = menu;
    [NSApp.mainMenu addItem:top];

    if (g_headless.load(std::memory_order_relaxed)) return;

    NSNotificationCenter* nc = NSNotificationCenter.defaultCenter;
    auto releaseBlock = ^(NSNotification* n) { (void)n; pointer_release_now(); port_kbm::global_mapper().clear_motion(); };
    [nc addObserverForName:NSApplicationWillResignActiveNotification object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSApplicationDidResignActiveNotification  object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSApplicationWillHideNotification         object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSApplicationWillTerminateNotification    object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSWindowDidResignKeyNotification          object:nil queue:nil usingBlock:releaseBlock];
    [nc addObserverForName:NSMenuDidBeginTrackingNotification        object:nil queue:nil usingBlock:^(NSNotification* n) {
        (void)n;
        g_menu_tracking.store(true, std::memory_order_release);
        port_kbm::global_mapper().set_suppressed(true);
        pointer_release_now();
    }];
    [nc addObserverForName:NSMenuDidEndTrackingNotification          object:nil queue:nil usingBlock:^(NSNotification* n) {
        (void)n;
        g_menu_tracking.store(false, std::memory_order_release);
        if (!g_controls_open.load(std::memory_order_relaxed))
            port_kbm::global_mapper().set_suppressed(false);
    }];

    /* Local event monitor: pump_messages_impl forwards all mouse & scroll events
     * through [NSApp sendEvent:], so deltaX/deltaY and wheel ticks arrive here. */
    const NSEventMask mask = NSEventMaskMouseMoved | NSEventMaskLeftMouseDragged |
                             NSEventMaskRightMouseDragged | NSEventMaskOtherMouseDragged |
                             NSEventMaskScrollWheel | NSEventMaskLeftMouseDown |
                             NSEventMaskFlagsChanged;
    [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent*(NSEvent* ev) {
        if (g_controls_open.load(std::memory_order_relaxed) ||
            g_menu_tracking.load(std::memory_order_relaxed) ||
            g_capturing_bind.load(std::memory_order_relaxed)) {
            return ev;
        }
        if (ev.type == NSEventTypeFlagsChanged) {
            if (ev.modifierFlags & NSEventModifierFlagCommand) pointer_release_now();
            return ev;
        }
        if (ev.type == NSEventTypeLeftMouseDown) {
            /* Clicking inside the game window re-captures after a Left Control release,
             * swallowing that click so it does not trigger an attack. */
            NSWindow* w = ev.window;
            if (w && w == NSApp.keyWindow && g_user_released.load(std::memory_order_relaxed) &&
                NSPointInRect(ev.locationInWindow, w.contentView.bounds)) {
                g_user_released.store(false, std::memory_order_relaxed);
                port_kbm::g_swallow_left_btn.store(true, std::memory_order_relaxed);
                update_pointer_capture_on_main();
                return nil;
            }
            return ev;
        }
        if (ev.type == NSEventTypeScrollWheel) {
            if (NSApp.active && std::fabs(ev.scrollingDeltaY) > 0.1)
                port_kbm::global_mapper().add_wheel(ev.scrollingDeltaY > 0 ? 1 : -1);
            return ev;
        }
        /* Mouse move / drag: feed deltas only while pointer is captured (or
         * cursor is inside the active game window). */
        if (g_pointer_captured.load(std::memory_order_relaxed)) {
            const double dx = ev.deltaX, dy = ev.deltaY;
            if (dx != 0.0 || dy != 0.0)
                port_kbm::global_mapper().add_mouse_delta(dx, dy);
        }
        return ev;
    }];
}

void kbm_frame_poll()
{
    port_kbm::hooks_poll();

    static uint32_t n = 0;
    if (n++ % 4) return;
    if (g_headless.load(std::memory_order_relaxed)) return;

    static bool menu_queued = false;
    if (!menu_queued && NSApp && NSApp.windows.count) {
        menu_queued = true;
        dispatch_async(dispatch_get_main_queue(), ^{ install_ui_and_monitors_on_main(); });
    }

    /* Left Control tap toggles pointer release (unless the user bound Left Control). */
    if (NSApp && NSApp.active && !g_controls_open.load(std::memory_order_relaxed) &&
        !g_capturing_bind.load(std::memory_order_relaxed)) {
        const CGEventFlags flags = CGEventSourceFlagsState(kCGEventSourceStateCombinedSessionState);
        if (flags & kCGEventFlagMaskCommand) {
            pointer_release_now();
        } else if (!port_kbm::global_mapper().is_key_bound(port_kbm::kVkLeftControl)) {
            static bool was_lctrl = false;
            const bool down = CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, port_kbm::kVkLeftControl);
            if (down && !was_lctrl) {
                const bool rel = !g_user_released.load(std::memory_order_relaxed);
                g_user_released.store(rel, std::memory_order_relaxed);
                if (rel) pointer_release_now();
            }
            was_lctrl = down;
        }
    }

    dispatch_async(dispatch_get_main_queue(), ^{ update_pointer_capture_on_main(); });
}

void kbm_start(const char*)
{
    const char* hl = getenv("PS3RECOMP_METAL_HEADLESS");
    g_headless.store(hl && *hl && strcmp(hl, "0") != 0, std::memory_order_release);

    if (!g_headless.load(std::memory_order_relaxed))
        install_exit_release();

    port_kbm::hooks_start();

    /* Names now and whenever the layout changes; a new version redraws the prompts. */
    dispatch_async(dispatch_get_main_queue(), ^{
        void (^names)(NSNotification*) = ^(NSNotification*) {
            port_kbm::refresh_key_names();
            auto& mm = port_kbm::global_mapper(); mm.set_config(mm.config());
        };
        names(nil);
        [NSDistributedNotificationCenter.defaultCenter
            addObserverForName:(__bridge NSString*)kTISNotifySelectedKeyboardInputSourceChanged
                        object:nil queue:NSOperationQueue.mainQueue usingBlock:names];
    });
}

void kbm_stop()
{
    pointer_release_now();
}

const bool g_kbm_registered = [] {
    PortExtensionCallbacks c{};
    c.start      = kbm_start;
    c.frame_poll = kbm_frame_poll;
    c.stop       = kbm_stop;
    return port_extension_register(&c) == 0;
}();

}  // namespace
#endif  // !PORT_KBM_STANDALONE
