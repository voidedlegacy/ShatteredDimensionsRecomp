/* button_art.mm -- keyboard keys where the game draws PlayStation buttons.
 *
 * Text prompts go through the game's token table (input_map.mm). A few prompts
 * are pictures instead: the mash-this-button prompts, the two sticks of the
 * first-person fights, and the controller diagram in the pause menu. These are
 * seven textures in BaseGameplay.pkz and Common.pkz. This file recognizes
 * their bytes as they are uploaded and draws the bound keys in the same cells,
 * so the game goes on animating and placing them. No game file or guest memory
 * changes. With a controller in use the original pictures come back. */
#import <AppKit/AppKit.h>
#import <CoreText/CoreText.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <string>
#include <vector>
#include "input_map.h"
#ifndef PORT_KBM_STANDALONE
#include "port_extension.h"
#include "rsx_draw_engine.h"
#endif

namespace {
using port_kbm::Action;
using port_kbm::Binding;
using port_kbm::BindKind;

constexpr int kScale = 2;       /* pixels drawn per texel of the original */

enum class Art { Circle, Triangle, Sticks, StickHooks, Diagram };
struct Known { uint64_t fnv; uint8_t fmt; uint16_t w, h; Art art; const char* name; };
constexpr Known kKnown[] = {
    { 0xa32aecf840118a9cull, 0x88,  64, 128, Art::Circle,     "SMN_PromptWebPullButton_PS3" },
    { 0x1b691546f0816fb1ull, 0x88,  64, 128, Art::Triangle,   "SMN_PromptWebPullButtonTriangle" },
    { 0x517adce4f1fbec36ull, 0x88, 128, 256, Art::Sticks,     "SM_PromptFirstPersonAction_PS3" },
    { 0x11d3d6dce64f3e9eull, 0x88, 128, 128, Art::StickHooks, "SM_PromptFirstPersonCombatUpperCut_PS3" },
    { 0x9351a85f034bf8c8ull, 0xA6, 512, 336, Art::Diagram,    "Menu_ControlPS3-LayoutA" },
    { 0x6f61ff30859daa63ull, 0xA6, 512, 336, Art::Diagram,    "Menu_ControlPS3-LayoutA-French" },
    { 0xd3155a303d62a0bbull, 0xA6, 512, 336, Art::Diagram,    "Menu_ControlPS3-LayoutA-Italian" },
    { 0x1ec5040c0b3240b4ull, 0xA6, 512, 336, Art::Diagram,    "Menu_ControlPS3-LayoutA-German" },
    { 0x4d0b16b26054f0a8ull, 0xA6, 512, 336, Art::Diagram,    "Menu_ControlPS3-LayoutA-Spanish" },
};

/* ---- drawing (CoreGraphics and CoreText only: this runs off the main thread) */
struct Canvas {
    int w, h;
    std::vector<uint8_t> px;
    CGContextRef c;
    Canvas(int w_, int h_) : w(w_), h(h_), px((size_t)w_ * h_ * 4)
    {
        CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        c = CGBitmapContextCreate(px.data(), w, h, 8, (size_t)w * 4, cs,
                                  (CGBitmapInfo)kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
        CGColorSpaceRelease(cs);
        CGContextTranslateCTM(c, 0, h); CGContextScaleCTM(c, 1, -1);     /* y down, as in the texture */
    }
    ~Canvas() { CGContextRelease(c); }
    Canvas(const Canvas&) = delete;
    void straight_alpha()
    {
        for (size_t i = 0; i < px.size(); i += 4)
            if (const int a = px[i + 3]; a && a < 255)
                for (int k = 0; k < 3; k++) px[i + k] = (uint8_t)std::min(255, (px[i + k] * 255 + a / 2) / a);
    }
};

void fill_round(CGContextRef c, CGRect r, double rad, double R, double G, double B, double A = 1)
{
    rad = std::min({ rad, r.size.width / 2, r.size.height / 2 });
    CGPathRef p = CGPathCreateWithRoundedRect(r, rad, rad, nullptr);
    CGContextSetRGBFillColor(c, R, G, B, A);
    CGContextAddPath(c, p); CGContextFillPath(c);
    CGPathRelease(p);
}

CTLineRef make_line(const std::string& s, double size, bool italic, double white)
{
    CTFontRef f = CTFontCreateWithName(italic ? CFSTR("HelveticaNeue-CondensedBlack") : CFSTR("HelveticaNeue-CondensedBold"),
                                       size, nullptr);
    if (italic) {
        const CGAffineTransform slant = CGAffineTransformMake(1, 0, 0.22, 1, 0, 0);
        CTFontRef g = CTFontCreateCopyWithAttributes(f, size, &slant, nullptr);
        CFRelease(f); f = g;
    }
    CGColorRef col = CGColorCreateSRGB(white, white, white, 1);
    NSDictionary* a = @{ (__bridge id)kCTFontAttributeName: (__bridge id)f,
                         (__bridge id)kCTForegroundColorAttributeName: (__bridge id)col };
    NSAttributedString* t = [[NSAttributedString alloc] initWithString:(@(s.c_str()) ?: @"?") attributes:a];
    CTLineRef l = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)t);
    CGColorRelease(col); CFRelease(f);
    return l;
}
double line_width(const std::string& s, double size)
{
    CTLineRef l = make_line(s, size, false, 1);
    const double w = CTLineGetTypographicBounds(l, nullptr, nullptr, nullptr);
    CFRelease(l);
    return w;
}
/* Capitals centred on cy; align 0 left of x, 0.5 centred on it, 1 ending at it. */
void text(CGContextRef c, const std::string& s, double x, double cy, double size, double align,
          double white = 1, bool italic = false)
{
    CTLineRef l = make_line(s, size, italic, white);
    const double w = CTLineGetTypographicBounds(l, nullptr, nullptr, nullptr);
    CGContextSaveGState(c);
    CGContextSetTextMatrix(c, CGAffineTransformMakeScale(1, -1));
    CGContextSetTextPosition(c, x - w * align, cy + size * 0.357);
    CTLineDraw(l, c);
    CGContextRestoreGState(c);
    CFRelease(l);
}

Binding bound(Action a)
{
    const auto& m = port_kbm::global_mapper();
    const Binding b = m.get_binding(a, 0);
    return b.empty() ? m.get_binding(a, 1) : b;
}

/* "Left Shift" -> two lines, an arrow key -> its arrow. */
std::vector<std::string> label(Binding b)
{
    if (b.empty()) return { "—" };
    if (b.kind == BindKind::Key && b.code >= 123 && b.code <= 126)
        return { b.code == 123 ? "←" : b.code == 124 ? "→" : b.code == 125 ? "↓" : "↑" };
    const std::string n = port_kbm::binding_display_name(b);
    const size_t sp = n.find(' ');
    if (sp == std::string::npos) return { n };
    return { n.substr(0, sp), n.substr(sp + 1) };
}

/* A mouse with the bound button lit. */
void draw_mouse(CGContextRef c, CGRect r, Binding b, bool lit)
{
    const double h = r.size.height, w = std::min(r.size.width, h * 0.68);
    const CGRect m = CGRectMake(CGRectGetMidX(r) - w / 2, r.origin.y, w, h);
    const double e = std::max(2.0, h * 0.035), split = m.origin.y + h * 0.42;
    fill_round(c, m, w * 0.48, 0.85, 0.87, 0.90);
    const CGRect in = CGRectInset(m, e, e);
    fill_round(c, in, w * 0.46, 0.13, 0.14, 0.16);
    CGContextSaveGState(c);
    CGPathRef p = CGPathCreateWithRoundedRect(in, in.size.width * 0.48, in.size.width * 0.48, nullptr);
    CGContextAddPath(c, p); CGContextClip(c); CGPathRelease(p);
    if (lit) CGContextSetRGBFillColor(c, 0.30, 0.72, 1.0, 1); else CGContextSetRGBFillColor(c, 0.20, 0.52, 0.78, 1);
    const double mid = CGRectGetMidX(m);
    if (b.kind == BindKind::MouseButton && b.code == 0)
        CGContextFillRect(c, CGRectMake(m.origin.x, m.origin.y, w / 2, split - m.origin.y));
    if (b.kind == BindKind::MouseButton && b.code == 1)
        CGContextFillRect(c, CGRectMake(mid, m.origin.y, w / 2, split - m.origin.y));
    if (b.kind == BindKind::MouseButton && b.code >= 3)
        CGContextFillRect(c, CGRectMake(m.origin.x, split + (b.code == 3 ? h * 0.17 : 0), w * 0.24, h * 0.15));
    CGContextSetRGBFillColor(c, 0.85, 0.87, 0.90, 1);
    CGContextFillRect(c, CGRectMake(m.origin.x, split - e / 2, w, e));
    CGContextFillRect(c, CGRectMake(mid - e / 2, m.origin.y, e, split - m.origin.y));
    CGContextRestoreGState(c);
    const bool wheel = b.kind == BindKind::MouseWheel || (b.kind == BindKind::MouseButton && b.code == 2);
    const CGRect wr = CGRectMake(mid - w * 0.09, m.origin.y + h * 0.12, w * 0.18, h * 0.20);
    fill_round(c, wr, w * 0.09, wheel ? 0.30 : 0.85, wheel ? 0.72 : 0.87, wheel ? 1.0 : 0.90);
    if (b.kind == BindKind::MouseWheel)
        text(c, b.code == 0 ? "↑" : "↓", mid, m.origin.y + h * 0.68, h * 0.36, 0.5);
}

/* A key cap filling r. Pressed: lower, lit blue. */
void draw_key(CGContextRef c, CGRect r, Binding b, bool pressed)
{
    if (b.kind == BindKind::MouseButton || b.kind == BindKind::MouseWheel) {
        draw_mouse(c, pressed ? CGRectInset(r, r.size.width * 0.03, r.size.height * 0.03) : r, b, pressed);
        return;
    }
    const double u = r.size.height, side = u * (pressed ? 0.05 : 0.13);
    if (pressed) { r.origin.y += u * 0.08; r.size.height -= u * 0.08; }
    fill_round(c, r, u * 0.18, 0.86, 0.88, 0.91);                                         /* outline */
    const CGRect body = CGRectInset(r, std::max(1.5, u * 0.03), std::max(1.5, u * 0.03));
    fill_round(c, body, u * 0.16, 0.05, 0.05, 0.06);
    CGRect top = body; top.size.height -= side;
    if (pressed) fill_round(c, top, u * 0.15, 0.10, 0.47, 0.82);
    else         fill_round(c, top, u * 0.15, 0.22, 0.235, 0.26);
    const auto l = label(b);
    double size = l.size() > 1 ? u * 0.34 : u * 0.62, widest = 0;
    for (const auto& s : l) widest = std::max(widest, line_width(s, size));
    if (const double room = top.size.width * 0.86; widest > room) size *= room / widest;
    const double cy = CGRectGetMidY(top), step = size * 1.02;
    for (size_t i = 0; i < l.size(); i++)
        text(c, l[i], CGRectGetMidX(top), cy + ((double)i - (l.size() - 1) / 2.0) * step, size, 0.5);
}

/* The mash prompts: the button up in the upper cell, down in the lower. */
void draw_button(Canvas& v, Action a)
{
    const double s = v.w;
    for (int down = 0; down < 2; down++)
        draw_key(v.c, CGRectMake(s * 0.07, down * s + s * 0.05, s * 0.86, s * 0.86), bound(a), down);
}

/* One stick in a cell of side s: its four keys at rest, and when it is pushed
 * the one key that does it, large and moved that way. */
enum Dir { None = -1, Up, Down, Left, Right };
void draw_stick(CGContextRef c, double x, double y, double s, bool right, Dir on)
{
    const Action keys[2][4] = {
        { Action::MoveForward, Action::MoveBack, Action::MoveLeft, Action::MoveRight },
        { Action::CamUp, Action::CamDown, Action::CamLeft, Action::CamRight } };
    double cx = x + s / 2, cy = y + s / 2;
    if (on != None) {
        const double k = s * 0.76, d = s * 0.10;
        cx += on == Left ? -d : on == Right ? d : 0;
        cy += on == Up ? -d : on == Down ? d : 0;
        draw_key(c, CGRectMake(cx - k / 2, cy - k / 2, k, k), bound(keys[right][on]), true);
        return;
    }
    for (int i = 0; i < 4; i++) {            /* the usual upside-down T */
        const double k = s * 0.32;
        const double kx = cx + (i == Left ? -s * 0.33 : i == Right ? s * 0.33 : 0);
        draw_key(c, CGRectMake(kx - k / 2, y + s * (i == Up ? 0.33 : 0.67) - k / 2, k, k), bound(keys[right][i]), false);
    }
}
/* Right stick in the left column, left stick in the right one, as the game has them. */
void draw_sticks(Canvas& v, const Dir (*rows)[2], int n)
{
    const double s = v.w / 2.0;
    for (int r = 0; r < n; r++) {
        draw_stick(v.c, 0, r * s, s, true, rows[r][0]);
        draw_stick(v.c, s, r * s, s, false, rows[r][1]);
    }
}

void draw_diagram(Canvas& v)
{
    CGContextRef c = v.c;
    const double k = v.w / 512.0;
    CGContextSetRGBFillColor(c, 0.42, 0.01, 0.02, 1); CGContextFillRect(c, CGRectMake(0, 0, v.w, v.h));
    CGContextSetRGBFillColor(c, 0.70, 0.04, 0.05, 1); CGContextFillRect(c, CGRectMake(0, 0, v.w, 14 * k));
    CGContextSetRGBFillColor(c, 0.075, 0.075, 0.08, 1); CGContextFillRect(c, CGRectMake(3 * k, 30 * k, v.w - 6 * k, v.h - 33 * k));
    text(c, "KEYBOARD & MOUSE", 15 * k, 15.5 * k, 21 * k, 0, 1, true);

    struct Row { const char* what; std::vector<Action> keys; const char* join; const char* note; };
    const Row left[] = {
        { "Move", { Action::MoveForward, Action::MoveLeft, Action::MoveBack, Action::MoveRight }, "", "" },
        { "Jump", { Action::Cross }, "", "" },
        { "Web Swing", { Action::R2 }, "", "hold" },
        { "Web Zip", { Action::R2 }, "", "tap" },
        { "Defensive Stance", { Action::L2 }, "", "hold" },
        { "Evasive Roll", { Action::L2, Action::Cross }, "+", "" },
        { "Spider-Sense", { Action::DpadDown }, "", "" },
        { "Rage / Accel. Vision", { Action::L1 }, "", "" } };
    const Row right[] = {
        { "Camera", {}, "", "Mouse" },
        { "Center Camera", { Action::R3 }, "", "" },
        { "Fast Attack", { Action::Square }, "", "" },
        { "Strong Attack", { Action::Triangle }, "", "" },
        { "Grab", { Action::Circle }, "", "" },
        { "Web Shot", { Action::R1 }, "", "" },
        { "Web of Destiny", { Action::Select }, "", "" },
        { "Pause", { Action::Start }, "", "" } };
    auto column = [&](const Row (&rows)[8], double x0, double x1) {
        for (int i = 0; i < 8; i++) {
            const Row& r = rows[i];
            const double cy = (51 + i * 33) * k, side = 25 * k;
            if (i) { CGContextSetRGBFillColor(c, 1, 1, 1, 0.07);
                     CGContextFillRect(c, CGRectMake(x0 * k, cy - 16.5 * k, (x1 - x0) * k, k)); }
            text(c, r.what, x0 * k, cy, 14 * k, 0);
            double x = x1 * k;
            for (size_t j = r.keys.size(); j-- > 0;) {
                const Binding b = bound(r.keys[j]);
                double w = side;
                if (b.kind == BindKind::Key) {
                    const auto l = label(b);
                    double t = 0;
                    for (const auto& s : l) t = std::max(t, line_width(s, side * (l.size() > 1 ? 0.34 : 0.5)));
                    w = std::max(side, t + side * 0.5);
                }
                draw_key(c, CGRectMake(x - w, cy - side / 2, w, side), b, false);
                x -= w + 3 * k;
                if (j && *r.join) { text(c, r.join, x - 4 * k, cy, 14 * k, 0.5); x -= 11 * k; }
            }
            if (*r.note) text(c, r.note, x - (r.keys.empty() ? 0 : 3 * k), cy, (r.keys.empty() ? 14 : 11) * k, 1,
                              r.keys.empty() ? 1 : 0.65);
        }
    };
    column(left, 14, 248);
    column(right, 268, 498);
    text(c, "To change keys, open Controls in the Mac menu bar.", v.w / 2.0, 318 * k, 12 * k, 0.5, 0.75);
}

void draw(Canvas& v, Art a)
{
    static const Dir sticks[4][2] = { { None, None }, { Right, Left }, { Up, Up }, { Down, Down } };
    static const Dir hooks[2][2]  = { { None, None }, { Left, Right } };
    switch (a) {
    case Art::Circle:     draw_button(v, Action::Circle); break;
    case Art::Triangle:   draw_button(v, Action::Triangle); break;
    case Art::Sticks:     draw_sticks(v, sticks, 4); break;
    case Art::StickHooks: draw_sticks(v, hooks, 2); break;
    case Art::Diagram:    draw_diagram(v); break;
    }
    v.straight_alpha();
}
}  // namespace

#ifdef PORT_KBM_STANDALONE
/* The pictures as PNG files, for a look without the game. */
bool port_button_art_png(const std::string& dir)
{
    for (int i = 0; i < 5; i++) {
        Canvas v(kKnown[i].w * kScale, kKnown[i].h * kScale);
        draw(v, kKnown[i].art);
        unsigned char* p = v.px.data();
        NSBitmapImageRep* r = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:&p pixelsWide:v.w pixelsHigh:v.h
            bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace
            bitmapFormat:NSBitmapFormatAlphaNonpremultiplied bytesPerRow:v.w * 4 bitsPerPixel:32];
        NSData* d = [r representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (![d writeToFile:@((dir + "/" + kKnown[i].name + ".png").c_str()) atomically:YES]) return false;
    }
    return true;
}
#else
namespace {
int replace(u32 fmt, u32 w, u32 h, const u8* src, u32 bytes, rsx_texture_replacement* out)
{
    uint64_t fnv = 0;
    for (const Known& k : kKnown) {
        if (k.fmt != (uint8_t)fmt || k.w != w || k.h != h) continue;
        if (!fnv) {
            const u32 n = std::min(bytes, ((w + 3) / 4) * ((h + 3) / 4) * ((fmt & 0x9Fu) == 0x86u ? 8u : 16u));
            fnv = 0xcbf29ce484222325ull;
            for (u32 i = 0; i < n; i++) fnv = (fnv ^ src[i]) * 0x100000001b3ull;
        }
        if (fnv != k.fnv) continue;
        const bool keys = port_kbm::global_mapper().last_device() == port_kbm::InputDevice::KeyboardMouse;
        fprintf(stderr, "[kbm-art] %s: %s\n", k.name, keys ? "keys" : "controller");
        if (!keys) return 1;
        @autoreleasepool {
            static std::vector<uint8_t> image;      /* RSX thread only */
            Canvas v((int)w * kScale, (int)h * kScale);
            draw(v, k.art);
            image = std::move(v.px);
            out->rgba = image.data(); out->w = (u32)v.w; out->h = (u32)v.h;
        }
        return 2;
    }
    return 0;
}
void art_prepare(const char*) { g_rsx_texture_replace = replace; }
const int registered = [] {
    PortExtensionCallbacks cb{};
    cb.prepare = art_prepare;
    return port_extension_register(&cb);
}();
}  // namespace

/* The keys or the device changed: draw the pictures again (sync_prompt_tokens). */
extern "C" void port_button_art_refresh(void) { g_rsx_texture_replace_gen = g_rsx_texture_replace_gen + 1u; }
#endif
