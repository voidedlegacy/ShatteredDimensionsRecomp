#pragma once
/* input_map.h -- native keyboard + mouse support, pad fallback, and Controls UI.
 *
 * Pure C++ core (InputMapper) uses an injectable InputSource so bindings,
 * two-slot lookup, direct mouse-to-angle conversion, velocity fallback,
 * multi-thread polling, focus loss, conflicts, and JSON persistence are all
 * testable headless without real OS events or pointer capture. */
#include <cstdint>
#include <mutex>
#include <string>
#include <vector>

struct CellPadKbmState;

namespace port_kbm {

enum class Action : int {
    MoveForward = 0,
    MoveBack,
    MoveLeft,
    MoveRight,
    CamUp,
    CamDown,
    CamLeft,
    CamRight,
    R3,
    Cross,
    Square,
    Triangle,
    Circle,
    R2,
    L2,
    R1,
    L1,
    DpadDown,
    L3,
    Start,
    Select,
    DpadUp,
    DpadLeft,
    DpadRight,
    Count
};

constexpr int kActionCount = static_cast<int>(Action::Count);
constexpr int kSlotsPerAction = 2;

enum class BindKind : uint8_t {
    None = 0,
    Key,          /* macOS CGKeyCode (0..127), including standalone modifiers */
    MouseButton,  /* 0=Left, 1=Right, 2=Middle, 3=Mouse 4 (Back), 4=Mouse 5 (Forward) */
    MouseWheel,   /* 0=Wheel Up, 1=Wheel Down */
};

struct Binding {
    BindKind kind = BindKind::None;
    uint16_t code = 0;

    bool empty() const { return kind == BindKind::None; }
    bool operator==(const Binding& o) const { return kind == o.kind && code == o.code; }
    bool operator!=(const Binding& o) const { return !(*this == o); }

    static Binding key(uint16_t vk) { return {BindKind::Key, vk}; }
    static Binding mouse(uint16_t btn) { return {BindKind::MouseButton, btn}; }
    static Binding wheel(uint16_t dir) { return {BindKind::MouseWheel, dir}; }
};

struct ActionInfo {
    Action      id;
    const char* json_key;
    const char* name;       /* plain PC action name shown in Controls window */
    const char* ps3_label;  /* PS3 button name shown in small muted text */
    const char* section;    /* UI grouping */
    uint16_t    pad_bit;    /* CELL_PAD_CTRL_* bit, or 0 for analog stick axes */
};

const ActionInfo& action_info(Action a);
const ActionInfo* find_action_by_key(const char* json_key);

struct Conflict {
    Action action;
    int    slot;
};

enum class InputDevice : uint8_t {
    Controller = 0,
    KeyboardMouse = 1,
};

/* Snapshot of all logical PC actions for one frame (evaluated from current bindings). */
struct ActionState {
    bool  down[kActionCount]{};
    float move_x = 0.0f;   /* [-1, +1], circularly normalized */
    float move_y = 0.0f;   /* [-1, +1], up = -1, down = +1 */
    float cam_x  = 0.0f;   /* [-1, +1], keyboard camera bindings only */
    float cam_y  = 0.0f;   /* [-1, +1], keyboard camera bindings only */
    bool  any_active = false;
};

/* Direct camera angle delta produced by mouse movement (frame-rate independent). */
struct CameraAngleDelta {
    float yaw = 0.0f;      /* radians to add to Camera3rd/Crawl/1st yaw (+left, -right) */
    float pitch = 0.0f;    /* radians to add to Camera3rd/1st pitch (+up, -down) */
    bool  moved = false;
};

/* Returns non-null cheat name if the binding uses keys 5-9 reserved by cheats.mm. */
const char* cheat_key_warning(Binding b);

/* Human-readable name for a binding using the active macOS keyboard layout
 * (UCKeyTranslate for printable keys; friendly labels for modifiers/mouse/wheel). */
std::string binding_display_name(Binding b);

/* Injectable host input source for deterministic testing. */
struct InputSource {
    bool     (*key_down)(uint16_t vk, void* ctx) = nullptr;
    bool     (*mouse_down)(uint16_t btn, void* ctx) = nullptr;
    uint64_t (*now_us)(void* ctx) = nullptr;
    void*    ctx = nullptr;
};

struct Config {
    Binding bindings[kActionCount][kSlotsPerAction]{};
    float   mouse_sensitivity = 1.0f;  /* 0.10 .. 3.00 */
    bool    invert_y = false;
};

Config default_config();

/* Default path: ~/Library/Application Support/Shattered Dimensions/controls.json,
 * overridden by PORT_CONTROLS_FILE when set and non-empty. */
std::string controls_file_path();

/* Radians per screen point at sensitivity 1.0 (900 px = 180 deg turn). */
constexpr float kMouseRadPerPx = 0.0035f;

class InputMapper {
public:
    explicit InputMapper(InputSource src = {});

    void set_source(InputSource src);
    void set_config(const Config& cfg);
    Config config() const;
    void reset_defaults();

    Binding get_binding(Action a, int slot) const;
    void set_binding(Action a, int slot, Binding b);
    void clear_binding(Action a, int slot);
    void set_sensitivity(float s);
    float sensitivity() const;
    void set_invert_y(bool inv);
    bool invert_y() const;

    /* Find every (other_action, slot) that already uses b. */
    std::vector<Conflict> find_conflicts(Action target, Binding b) const;
    /* Clears b from all other actions, then assigns (target, slot). */
    void assign_replacing_conflicts(Action target, int slot, Binding b);

    /* Suppress all game output (while Controls window, menu, or capture is active). */
    void set_suppressed(bool s);
    bool suppressed() const;

    /* Track which input device was last used (switches automatically on input). */
    void note_controller_activity();
    InputDevice last_device() const;

    /* Monotonic counter bumped on every binding/config change (for live prompt updates). */
    uint64_t config_version() const;

    /* Primary (or secondary if primary cleared) human-readable name for an action. */
    std::string primary_binding_name(Action a) const;

    /* Feed host mouse deltas (screen points) and scroll wheel ticks (+1 up, -1 down).
     * Safe to call from UI/main thread concurrently with gameplay/pad threads. */
    void add_mouse_delta(double dx, double dy);
    void add_wheel(int dir);
    void clear_motion();

    /* True if virtual keycode vk is bound to any action. */
    bool is_key_bound(uint16_t vk) const;

    /* Native route: evaluate all bound actions for this frame. Thread-safe. */
    ActionState poll_actions(bool focused);

    /* Native direct-angle camera route: atomically consume accumulated mouse
     * movement as a frame-rate-independent angle delta (radians). Zeroes
     * immediately on focus loss or suppression. */
    CameraAngleDelta take_camera_angle_delta(bool focused, bool game_inv_x = false, bool game_inv_y = false);

    /* Fallback velocity camera route (used for unhooked exotic cameras and pad
     * fallback): integrates mouse velocity into normalized [-1, +1] stick rate. */
    void poll_mouse_rate(bool focused, float& out_nx, float& out_ny);

    /* Pad fallback route: poll into PS3 CellPadKbmState (with 0.30 game stick
     * deadzone compensation). Thread-safe. */
    void poll_pad(CellPadKbmState* out, bool focused);

    /* Persist / load JSON. Missing or corrupt file keeps defaults and returns false. */
    bool save(const std::string& path) const;
    bool load(const std::string& path);

private:
    bool binding_down_locked(Binding b, uint64_t now_us) const;
    void step_mouse_vel_locked(bool focused, uint64_t now_us);
    static uint8_t rate_to_stick_axis(double norm);

    mutable std::mutex mu_;
    InputSource src_{};
    Config cfg_{};
    uint64_t cfg_ver_ = 1;
    bool suppressed_ = false;
    InputDevice last_device_ = InputDevice::KeyboardMouse;

    /* Direct-angle mouse accumulator (consumed atomically by camera Update hooks). */
    double angle_dx_ = 0.0;
    double angle_dy_ = 0.0;

    /* Velocity fallback accumulator (for unhooked cameras / pad fallback). */
    double   accum_dx_ = 0.0;
    double   accum_dy_ = 0.0;
    double   vel_x_ = 0.0;
    double   vel_y_ = 0.0;
    uint64_t last_step_us_ = 0;
    uint64_t last_motion_us_ = 0;
    uint64_t wheel_up_until_us_ = 0;
    uint64_t wheel_down_until_us_ = 0;
};

/* Global runtime mapper instance used by native hooks, pad fallback, and Controls UI. */
InputMapper& global_mapper();

/* Render the Controls window off-screen to a PNG file (never shown on screen). */
bool render_controls_window_png(const char* png_path, bool show_sample_conflict = false);

}  // namespace port_kbm
