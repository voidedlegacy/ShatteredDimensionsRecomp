cmake_minimum_required(VERSION 3.20)
project(ShatteredPort
    VERSION 0.1.0
    LANGUAGES C CXX
    DESCRIPTION "Recompiled PS3 game project (ps3recomp)"
)

# ---------------------------------------------------------------------------
# Standards
# ---------------------------------------------------------------------------
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE "PortO1")
endif()
if(WIN32)
  # Imported libraries do not know "PortO1". Never their Debug ones: those need another C runtime.
  set(CMAKE_MAP_IMPORTED_CONFIG_PORTO1 Release RelWithDebInfo "")
endif()
set(CMAKE_C_STANDARD 17)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# Prefer Ninja if available
if(NOT CMAKE_GENERATOR MATCHES "Ninja" AND NOT DEFINED ENV{CMAKE_GENERATOR})
    message(STATUS "Tip: use -G Ninja for faster builds")
endif()

# ---------------------------------------------------------------------------
# The two directories this project is built from
# ---------------------------------------------------------------------------
# PS3RECOMP_DIR is the toolkit checkout: include/, runtime/, libs/, tools/.
# RECOMP_DIR is where the lifter's output for THIS game lives. They are
# separate on purpose -- a port keeps its generated code in its own tree and
# points at whatever toolkit checkout it is building against:
#
#   cmake -B build -G Ninja \
#         -DPS3RECOMP_DIR=/path/to/ps3recomp \
#         -DRECOMP_DIR=/path/to/my_game/recompiled
#
if(NOT DEFINED PS3RECOMP_DIR)
    # Default: this project is still sitting inside ps3recomp/templates/project/
    get_filename_component(PS3RECOMP_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../" ABSOLUTE)
endif()
get_filename_component(PS3RECOMP_DIR "${PS3RECOMP_DIR}" ABSOLUTE)

set(RECOMP_DIR "${CMAKE_CURRENT_SOURCE_DIR}/recompiled" CACHE PATH
    "Directory holding the lifter's output: ppu_recomp.h and the lifted sources")
get_filename_component(RECOMP_DIR "${RECOMP_DIR}" ABSOLUTE)

message(STATUS "ps3recomp SDK:   ${PS3RECOMP_DIR}")
message(STATUS "Lifted output:   ${RECOMP_DIR}")

if(NOT EXISTS "${RECOMP_DIR}/ppu_recomp.h")
    message(FATAL_ERROR
        "No ppu_recomp.h in ${RECOMP_DIR}.\n"
        "That header and the lifted sources beside it are what "
        "tools/ppu_lifter.py writes. Run the lifter, drop its output there, "
        "or point -DRECOMP_DIR= at wherever it already is.")
endif()

# The lifted translation units. A game's lift is hundreds of generated files,
# so they are globbed rather than listed; re-run CMake after a fresh lift.
file(GLOB RECOMP_SOURCES CONFIGURE_DEPENDS
    "${RECOMP_DIR}/*.c"
    "${RECOMP_DIR}/*.cpp"
)
set(PORT_GENERATED_DIR "${CMAKE_CURRENT_SOURCE_DIR}" CACHE PATH "Generated GameLogic, SPURS and DSP sources")
file(GLOB GAMELOGIC_SOURCES CONFIGURE_DEPENDS
    "${PORT_GENERATED_DIR}/recompiled_gamelogic2/*.cpp")
list(FILTER RECOMP_SOURCES EXCLUDE REGEX "ppu_hle_nids")
if(NOT RECOMP_SOURCES)
    message(FATAL_ERROR
        "${RECOMP_DIR} has a ppu_recomp.h but no .c or .cpp beside it. The "
        "lifted functions and the function table live in those; without them "
        "there is nothing to run.")
endif()
list(LENGTH RECOMP_SOURCES RECOMP_SOURCE_COUNT)

# ---------------------------------------------------------------------------
# Rust (../rust)
# ---------------------------------------------------------------------------
# Cargo builds one static library, inside this build directory. The recompiled
# functions it replaces are listed here and wired up in rust_hooks.cpp.
include("${CMAKE_CURRENT_SOURCE_DIR}/../rust/cmake/ReplaceLifted.cmake")
shattered_replace_lifted(RECOMP_SOURCES
    func_004BDE18       # strlen
    func_0024C718       # the vblank handler (frame_rate.cpp decides when it runs)
    func_004BA4AC       # memcpy
    func_004DECCC       # memset
    func_004DEDA0       # memcmp
    func_004D522C       # strcpy
    func_004D5640       # strncpy
    func_004D50D8       # strcmp
    func_004D547C       # strncmp
    func_004BF8EC       # wcslen
    func_00474FF0       # the frame clock (frame_rate.cpp sets its shortest frame)
    func_002ACB48       # pad data to axis values
    # Audio: gain and pan
    func_00094768       # a gain for each speaker
    func_000947E0       # a gain for each effect channel
    func_00073218       # panning
    func_000738B8       # a curve's value
    func_00073848       # one source from two
    func_000720C0       # the way out of a room
    func_00081AA4       # all ways to the listener
    func_00071F50       # a listener's environment
    func_0007E868       # a cue's own gain
    func_0008A7C0       # a stream's gains
    func_003E5130       # a category's volume
    # Audio: time, pitch and fades
    func_0007CD98       # the Doppler effect
    func_0007CF10       # a cue's velocity, from its positions
    func_0007ECC8       # a cue's velocity, as given
    func_0007D238       # a cue's pitch, from its variables
    func_0007D2D0       # a cue's volume, from its variables
    func_0007D3C0       # an envelope's value
    func_0007D470       # a step of the pitch envelope
    func_0007D500       # a step of the volume envelope
    func_00077768       # fades
    func_0008AAD8       # a stream's frequency
    func_003E519C       # a category's pitch
    # Audio: variables and volume commands
    func_0007E4D8       # get a cue's variable
    func_0007E3B8       # set a cue's variable
    func_0006F5D0       # a cue by its ID
    func_0006F4B4       # the volume of all cues
    func_0006F388       # the volume of a category's cues
    func_000709E0       # the volume of one cue
    func_00070968       # the pitch of one cue
    func_00087A04       # pass a volume and a pitch on
    func_00089C94       # three factors of a stream's volume
    func_00089CB4
    func_00089CD4
    func_00089CF4       # three parts of its pitch
    func_00089D14
    func_00089D34
    # Audio: positions and layout
    func_00089E8C       # the part to play
    func_00096444       # bytes played
    func_0008A02C       # the next point to change at
    func_00090868       # whether waves are alike
    func_0008DF60       # which of two voices goes first
    func_005036BC       # cut a route
    func_00503808       # make a route
    func_0050A160       # where an SPU program's parts are
    func_00510644       # clamp a number
    # Audio: AudioMgr and the mixer loop
    func_00090380       # open the port, the mixer and the thread
    func_00090010       # what that thread does
    func_00090194       # end all of it
    func_00090314       # the same, and free it
    func_00090358       # the same by another name
    func_00095CF0       # a stream's gains, for the mixer
    func_004FBA78       # cellMSSystemConfigureLibAudio
    func_004FBC60       # cellMSSystemGetNeededMemorySize
    func_004FDA6C       # cellMSSystemSignalSPU: mix two blocks
    func_004FBF40       # cellMSSystemGenerateCallbacks
    # The imports from cellAudio. Rust is behind them only with PORT_RUST_AUDIO=1.
    func_005ACFD8       # cellAudioInit
    func_005AD078       # cellAudioQuit
    func_005AD098       # cellAudioPortOpen
    func_005ACFF8       # cellAudioPortClose
    func_005AD058       # cellAudioPortStart
    func_005AD018       # cellAudioPortStop
    func_005AD038)      # cellAudioGetPortConfig
shattered_replace_lifted(GAMELOGIC_SOURCES
    gl_func_30861958    # scalar getter
    gl_func_3075D284    # flag getter
    gl_func_3084EFC0    # word increment
    gl_func_3087A820    # scalar copy
    # HealthBar
    gl_func_3054ADD8    # subtract
    gl_func_3054AE14    # add
    gl_func_3054AE4C    # set
    gl_func_3054AE70    # drain
    gl_func_3054AF48    # regenerate
    # Cameras
    gl_func_30874D60    # Camera3rd, one step of a scripted turn
    gl_func_30874EB0    # Camera3rd, wrap the yaw
    gl_func_30874EF4    # Camera3rd, clamp the pitch
    gl_func_30878E88    # Camera3rdCombat, distance
    gl_func_30899F98    # CameraRubberBand, distance
    gl_func_3087D548    # CameraCrawl, new surface
    gl_func_308732D4    # BaseCamera, load the configuration
    gl_func_30873388    # BaseCamera, reset
    gl_func_308750F4    # Camera3rd, reset
    gl_func_30879FC0    # Camera3rdLoose, reset
    gl_func_3087A634    # Camera3rdTransition, reset
    gl_func_30871F10    # BaseCamera, focus offset
    gl_func_308FC858    # Camera3rdCrawl, focus offset
    gl_func_30871860    # BaseCamera, slot +0x58
    gl_func_30881F7C    # CameraCrawlDrop, start
    gl_func_308FD7B8    # Camera3rdFinisher, slot +0x78
    # Cameras that call the engine. input_map.mm wraps the updates in
    # gl_function_table, for the mouse, and the game's message handler below. The
    # same as for God Mode goes for them.
    gl_func_30871438    # where the right stick is
    gl_func_30874FD0    # Camera3rd, yaw along a vector
    gl_func_3087500C    # Camera3rd, pitch along a vector
    gl_func_30877144    # Camera3rd, turn along a vector
    gl_func_30877364    # Camera3rd, take the stick
    gl_func_30877908    # Camera3rd, a scripted turn
    gl_func_30878130    # Camera3rd, look at an object
    gl_func_30876854    # Camera3rd, turn behind the target
    gl_func_30876A98    # Camera3rd, back to the rest pitch
    gl_func_308764A8    # Camera3rd, lean
    gl_func_30876C5C    # Camera3rd, load the configuration
    gl_func_30877C00    # Camera3rd, message handler
    gl_func_30878394    # Camera3rd, update
    gl_func_30878D90    # Camera3rdCombat, message handler
    gl_func_308793D8    # Camera3rdCombat, update
    gl_func_3089A144    # CameraRubberBand, message handler
    gl_func_3089A1BC    # CameraRubberBand, update
    gl_func_3089EB58    # CameraWebSwing, limits of the pitch
    gl_func_3089F674    # CameraWebSwing, update
    gl_func_308FC568    # Camera3rdCrawl, normal
    gl_func_3087DE98    # CameraCrawl, turn to the surface
    gl_func_3087E378    # CameraCrawl, start
    gl_func_3087D2C0    # CameraCrawl, position
    gl_func_3087DC5C    # CameraCrawl, direction
    gl_func_3087E1D0    # CameraCrawl, update
    gl_func_3088C6EC    # CameraFocus, update
    # Input managers
    gl_func_30753DB8    # add a binding
    gl_func_307550C4    # add a group of bindings
    gl_func_30753E78    # set the mask of an entry
    gl_func_30755830    # clear the game's bindings
    gl_func_30754C40    # text for a button
    gl_func_30754BC0    # release the pads
    gl_func_30754C0C    # value of a binding (base class)
    gl_func_30752760    # button of a binding
    gl_func_30844868    # the same, one class down
    gl_func_307527A4    # pad has input
    gl_func_30751E58    # masks of the menus
    gl_func_308433CC    # masks of the game
    gl_func_30844A98    # map the controls
    gl_func_30754320    # find the values of all IDs
    gl_func_30754CAC    # message handler (base class)
    gl_func_30753154    # message handler (menus)
    gl_func_30844414    # message handler (game)
    gl_func_30753A00    # value of a binding (menus)
    gl_func_30844890    # value of a binding (game)
    # Fights. cheats.mm wraps the Scorpion's hit in gl_function_table and the sand
    # enemies' message handlers, which stay as they are. As
    # for God Mode.
    gl_func_3050E1B4    # modifiers of an actor's numbers
    gl_func_304DAD04    # Scorpion, damage behind his armor
    gl_func_307CD558    # Scorpion, begin a round
    gl_func_304DAD34    # Scorpion, a value of his configuration
    gl_func_307CCF04    # Scorpion, a value that is 5 once
    gl_func_307CCEC8    # Scorpion, next attack
    gl_func_3084CAF8    # best rank of the level
    gl_func_3084CAD4    # handle of the combo meter
    gl_func_3084CD18    # empty a copy of the statistics
    gl_func_3084DAC8    # empty the statistics
    gl_func_3084D350    # keep the essence for a restart
    gl_func_30787458    # state of an object
    gl_func_30787450    # state an object was asked for
    gl_func_307874E0    # the same
    gl_func_307CF3C8    # Scorpion, hit
    gl_func_307CD3F0    # Scorpion, count damage for the round
    gl_func_304E8268    # Scorpion, hit without a shield
    gl_func_304DAEE4    # Scorpion, message to all around
    gl_func_304679A0    # ComboScoreManager, message handler
    gl_func_304678B4    # combo scorer, pay, clear and push
    gl_func_30466F08    # combo scorer, push a move
    gl_func_30466F74    # combo scorer, clear
    gl_func_30466FDC    # combo scorer, pay
    gl_func_30467044    # combo scorer, first weights
    gl_func_30467294    # combo scorer, the last move landed
    gl_func_30463DB0    # combo meter, end a combo that is over
    gl_func_30464284    # combo meter, run anew
    gl_func_304651E8    # ComboManager, message handler
    gl_func_3046455C    # whether a move is blocked
    gl_func_3084CB28    # combo meter, a combo is over
    gl_func_3084DDCC    # a hit landed
    gl_func_3084D370    # an emblem was found
    gl_func_306B20C0    # metro, damage
    gl_func_3018C620    # sand enemy, whether it minds an attacker
    gl_func_30244F50    # sand enemy, hit
    gl_func_30244B70    # sand enemy, looks
    gl_func_3024ADD4    # big sand enemy, hit
    gl_func_309569F0    # hero, hit
    gl_func_30207618    # dam worker, hit
    gl_func_304F8364    # civilian, hit
    gl_func_307873F4    # ask an object for a state
    gl_func_307872C4    # message handler of all objects with states
    # HealthManager
    gl_func_3054C280    # OnInit
    gl_func_3054C528    # heal
    gl_func_3054C8E0    # state 1, update
    gl_func_3054CEB0    # apply the regeneration upgrades
    gl_func_3054D1BC    # state 1, enter
    gl_func_3054D210    # set total health
    gl_func_3054D5C4    # damage
    # Its message handler. God Mode (cheats.mm) wraps what gl_function_table has
    # for this address, so it has to be replaced here, by name, and must never be
    # given to ppu_register_function: that would take the wrapper off.
    gl_func_3054DBE4
    # SkillsManager, the Web of Destiny. 0x308F9028 is a place inside the message
    # handler, not a function: there is nothing to replace.
    gl_func_308F4EA8    # load the rows from record A
    gl_func_308F4FE4    # store them there
    gl_func_308F63E8    # store what is recorded at once
    gl_func_308F6C10    # track a challenge
    gl_func_308F6DC0    # start a level again
    gl_func_308F6C74    # is it tracked
    gl_func_308F6CAC    # and of this level
    gl_func_308F62C0    # not a character upgrade
    gl_func_308F69C4    # tier of an upgrade
    gl_func_308F73D0    # set the state of a challenge
    gl_func_308F869C    # update
    gl_func_308F7008    # make a checkpoint
    gl_func_308F70C8    # back to the checkpoint
    gl_func_308F50D4    # write the save file
    gl_func_308F7E1C    # load the save file
    gl_func_308F71E0    # new game
    gl_func_30427608    # gallery and videos of all levels
    gl_func_308F5430    # text of a challenge's progress
    gl_func_308F4E40    # send: cancel all timers
    gl_func_308F5174    # send: add progress
    gl_func_308F5214    # send: reset progress
    gl_func_308F5310    # send: set the state
    gl_func_308F53BC    # send: end a timer
    gl_func_308F6AB4    # send: pause a timer
    gl_func_308F6B28    # send: reset a timer
    gl_func_308F6B9C    # send: cancel a timer
    gl_func_308F6D20    # send: start a timer
    # What the cheats use: the message handler through the engine, and the other
    # two through gl_function_table. The same as for God Mode goes for them.
    gl_func_308F88A4    # message handler
    gl_func_308F56A4    # send: give or take an upgrade
    gl_func_308F97E0    # gallery of a level
    # Streaming: the zones of a level, and checkpoints.
    gl_func_308BBED0    # where the hero starts
    gl_func_308BC664    # the same, 0 for none
    gl_func_308BBEF8    # is there one
    gl_func_308BBEB8    # who is told about them
    gl_func_308BBF44    # does the display show them
    gl_func_3082FEFC    # a word about the level
    gl_func_3084C9D4    # statistics: clear
    gl_func_3084D188    # to the checkpoint
    gl_func_3084D8D4    # to the start of the level too
    gl_func_3084D048    # back to the checkpoint
    gl_func_3084CE6C    # back to the start of the level
    gl_func_307341E8    # manager: enter a zone
    gl_func_3073384C    # get what it needs
    gl_func_307347EC    # a package is there
    gl_func_308BCE08    # the hero is in an area
    gl_func_308BBFE4    # areas that lead to checkpoints
    gl_func_308BC1CC    # take them away
    gl_func_308BC29C    # what comes and goes with checkpoints
    gl_func_30830D4C    # where the level starts next
    gl_func_308BC594    # back to the start of the level
    gl_func_308BC6A4    # none, for a new level
    gl_func_3083428C    # back to the checkpoint
    gl_func_308BBCF0    # tell the level's control
    gl_func_308BBD64    # tell everybody
    # level_warp.cpp, a test tool, wraps these two through gl_function_table. The
    # same as for God Mode goes for them.
    gl_func_307355D4    # manager: message handler
    gl_func_308BC77C)   # reach a checkpoint

get_filename_component(RUST_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/.." ABSOLUTE)
find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{HOME}/.cargo/bin" REQUIRED)
set(RUST_TARGET_DIR "${CMAKE_BINARY_DIR}/rust-target")
# Everything but Debug is an optimised build, PortO1 included.
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    set(RUST_PROFILE_ARGS "")
    set(RUST_PROFILE_DIR "debug")
else()
    set(RUST_PROFILE_ARGS "--release")
    set(RUST_PROFILE_DIR "release")
endif()
set(RUST_LIB "${RUST_TARGET_DIR}/${RUST_PROFILE_DIR}/${CMAKE_STATIC_LIBRARY_PREFIX}shattered_core${CMAKE_STATIC_LIBRARY_SUFFIX}")
set(RUST_ENV "CARGO_TARGET_DIR=${RUST_TARGET_DIR}")
if(CMAKE_OSX_DEPLOYMENT_TARGET)
    list(APPEND RUST_ENV "MACOSX_DEPLOYMENT_TARGET=${CMAKE_OSX_DEPLOYMENT_TARGET}")
endif()
# The SPURS jobs are in the same library: shattered_core depends on shattered_spurs.
file(GLOB_RECURSE RUST_SOURCES CONFIGURE_DEPENDS
     "${RUST_ROOT}/rust/shattered_core/src/*.rs" "${RUST_ROOT}/rust/shattered_spurs/src/*.rs")
add_custom_command(
    OUTPUT "${RUST_LIB}"
    COMMAND "${CMAKE_COMMAND}" -E env ${RUST_ENV}
            "${CARGO_EXECUTABLE}" build --offline --locked ${RUST_PROFILE_ARGS}
            --package shattered_core --manifest-path "${RUST_ROOT}/Cargo.toml"
    # Cargo leaves the file alone when nothing changed, and Ninja would ask again.
    COMMAND "${CMAKE_COMMAND}" -E touch "${RUST_LIB}"
    DEPENDS ${RUST_SOURCES} "${RUST_ROOT}/Cargo.toml" "${RUST_ROOT}/Cargo.lock"
            "${RUST_ROOT}/rust/shattered_core/Cargo.toml" "${RUST_ROOT}/rust/shattered_spurs/Cargo.toml"
    COMMENT "Building the Rust code"
    VERBATIM)
add_custom_target(shattered_rust_build DEPENDS "${RUST_LIB}")
add_library(shattered_rust STATIC IMPORTED)
set_target_properties(shattered_rust PROPERTIES
    IMPORTED_LOCATION "${RUST_LIB}"
    INTERFACE_INCLUDE_DIRECTORIES "${RUST_ROOT}/rust/include")
add_dependencies(shattered_rust shattered_rust_build)
message(STATUS "Lifted sources:  ${RECOMP_SOURCE_COUNT} file(s)")

# ---------------------------------------------------------------------------
# Linux and Windows: SDL2 and Vulkan
# ---------------------------------------------------------------------------
# macOS has files of its own for the window, the menus and the setup. Elsewhere
# app_sdl2.cpp, input_sdl2.cpp and platform_sdl2.cpp do that, with
# patches/ps3recomp-vulkan.patch in the toolkit.
if(NOT APPLE)
    option(PORT_SDL2 "The window, input and setup of a game to play (OFF: the bare runner)" ON)
    if(PORT_SDL2)
        set(PS3RECOMP_RSX_VULKAN ON CACHE BOOL "The renderer PORT_SDL2 needs" FORCE)
        file(STRINGS "${PS3RECOMP_DIR}/libs/video/rsx_vulkan_backend.h" _host_window REGEX "RSX_VULKAN_HOST_WINDOW")
        if(NOT _host_window)
            message(FATAL_ERROR "patches/ps3recomp-vulkan.patch is not applied to ${PS3RECOMP_DIR}. port/build_portable.py does that.")
        endif()
    endif()
endif()

# ---------------------------------------------------------------------------
# ps3recomp runtime library
# ---------------------------------------------------------------------------
# Built from source as a subdirectory rather than imported as a prebuilt
# archive. A static library carries none of its own link requirements, so an
# imported one arrives without SDL2, pthreads, the Metal frameworks or the
# Winsock/XInput imports -- the link then fails on every platform for a
# different reason. add_subdirectory hands all of that over with the target.
add_subdirectory("${PS3RECOMP_DIR}" "${CMAKE_BINARY_DIR}/ps3recomp_sdk"
                 EXCLUDE_FROM_ALL)
if(APPLE AND NOT TARGET ps3recomp_msl_translation)
    message(FATAL_ERROR "Metal shader translation requires glslang and spirv-cross. Install both with Homebrew.")
endif()

# ---------------------------------------------------------------------------
# The HLE NID table
# ---------------------------------------------------------------------------
# Maps each firmware import NID onto the handler in the runtime that answers
# it. A port may keep a hand-curated one beside its lift; otherwise generate
# the canonical every-module table, which is what the toolkit's own boot
# harness uses.
if(EXISTS "${RECOMP_DIR}/ppu_hle_nids.cpp")
    set(HLE_NID_TABLE "${RECOMP_DIR}/ppu_hle_nids.cpp")
    message(STATUS "HLE NID table:   ${HLE_NID_TABLE}")
else()
    find_package(Python3 COMPONENTS Interpreter REQUIRED)
    set(HLE_NID_TABLE "${CMAKE_CURRENT_BINARY_DIR}/ppu_hle_nids.cpp")
    # The generator discovers handlers from library definitions. Rebuild when
    # an existing module changes, and reconfigure when a new module is added.
    file(GLOB_RECURSE HLE_NID_SOURCES CONFIGURE_DEPENDS
        "${PS3RECOMP_DIR}/libs/*.c")
    # A removed input cannot make the output older than a remaining dependency.
    # Track the list itself so deletions also remove stale handler references.
    set(HLE_NID_SOURCE_LIST "${CMAKE_CURRENT_BINARY_DIR}/hle_nid_sources.txt")
    file(GENERATE OUTPUT "${HLE_NID_SOURCE_LIST}" CONTENT "${HLE_NID_SOURCES}\n")
    add_custom_command(
        OUTPUT "${HLE_NID_TABLE}"
        COMMAND "${Python3_EXECUTABLE}"
                "${PS3RECOMP_DIR}/tools/gen_hle_nids.py"
                --out "${HLE_NID_TABLE}" --all
        DEPENDS "${PS3RECOMP_DIR}/tools/gen_hle_nids.py"
                "${PS3RECOMP_DIR}/tools/nid_database.py"
                ${HLE_NID_SOURCES} "${HLE_NID_SOURCE_LIST}"
        COMMENT "Generating the HLE NID -> handler table")
    message(STATUS "HLE NID table:   generated (every module)")
endif()

# ---------------------------------------------------------------------------
# The game executable
# ---------------------------------------------------------------------------
# The PPU boot scaffold is compiled here rather than taken from the runtime
# library: every one of these files #includes the lifter's per-game
# ppu_recomp.h, so they can only be built against a particular lift.
set(PS3RECOMP_SCAFFOLD
    "${PS3RECOMP_DIR}/runtime/ppu/ppu_loader.cpp"
    "${PS3RECOMP_DIR}/runtime/ppu/ppu_hle.cpp"
    "${PS3RECOMP_DIR}/runtime/ppu/ppu_fs.cpp"
    "${PS3RECOMP_DIR}/runtime/ppu/ppu_sysprx.cpp"
)

# ---------------------------------------------------------------------------
# Lifted SPU images (optional)
# ---------------------------------------------------------------------------
# A title that runs SPU work gets its images lifted into <SPU_DIR>/<image>/ by
# tools/spu_lifter.py, with a registration TU generated by
# tools/build_spu_workloads.py. cellSpurs dispatches them by content
# fingerprint, so the generated table is keyed to the images THIS build ships:
# a table generated from another release registers signatures that can never
# match, which is worse than shipping none. Both the table and the job-module
# registry self-register from constructors and are therefore optional -- a tree
# that has not lifted its SPU images yet configures and links without them.
set(SPU_DIR "${CMAKE_CURRENT_SOURCE_DIR}/spu" CACHE PATH
    "Directory holding the lifted SPU images (<SPU_DIR>/<image>/spu_recomp.c)")
option(PORT_ENABLE_SPU "Compile and register the title's lifted SPU images" ON)

set(PORT_SPU_INPUTS "" CACHE STRING
    "Input files to scan for all embedded SPU ELF programs (semicolon-separated decrypted ELF/PRX/data paths)")
set(SPU_SOURCES "")
if(PORT_ENABLE_SPU AND PORT_SPU_INPUTS)
    include("${PS3RECOMP_DIR}/cmake/PS3RecompSPU.cmake")
    ps3recomp_generate_spu("${CMAKE_CURRENT_BINARY_DIR}/generated_spu" ${PORT_SPU_INPUTS})
    list(APPEND SPU_SOURCES ${SPU_GENERATED_SOURCES}
         "${PS3RECOMP_DIR}/runtime/spu/spu_dispatch_mt.c")
elseif(PORT_ENABLE_SPU)
    file(GLOB SPU_LIFTED CONFIGURE_DEPENDS "${SPU_DIR}/*/spu_recomp.c")
    if(SPU_LIFTED)
        list(LENGTH SPU_LIFTED SPU_IMAGE_COUNT)
        message(STATUS "Lifted SPU:      ${SPU_IMAGE_COUNT} image(s)")
        # The musttail indirect-branch fast path. Excluded from the runtime
        # library on purpose (see the SDK root CMakeLists): it must be built
        # here, by clang, or the tail call degrades to a plain call and a guest
        # loop that branches indirectly walks the thread stack off its guard
        # page a few thousand iterations in.
        list(APPEND SPU_SOURCES ${SPU_LIFTED}
             "${PS3RECOMP_DIR}/runtime/spu/spu_dispatch_mt.c")
        # Generated beside the lift; each is present only once its generator
        # has been run, so each is included only if it is actually here.
        foreach(gen IN ITEMS spu_workloads.c jobmods_register.c taskset_policy_bytes.c)
            if(EXISTS "${SPU_DIR}/${gen}")
                list(APPEND SPU_SOURCES "${SPU_DIR}/${gen}")
            else()
                message(STATUS "  (no ${gen} -- not registered)")
            endif()
        endforeach()
    else()
        message(STATUS "Lifted SPU:      none found in ${SPU_DIR}")
    endif()
endif()

add_executable(${PROJECT_NAME}
    main.cpp
    port_modules.cpp
    gamelogic_table.cpp
    port_extension.cpp
    frame_rate.cpp
    rust_hooks.cpp
    input_core.cpp
    input_hooks.cpp
    cheats.cpp
    ${PS3RECOMP_SCAFFOLD}
    ${HLE_NID_TABLE}
    ${RECOMP_SOURCES}
    ${GAMELOGIC_SOURCES}
    ${SPU_SOURCES}
)

target_link_libraries(${PROJECT_NAME} PRIVATE shattered_rust)

# The sound device of PORT_RUST_AUDIO=1 is SDL's, as the runtime's is off Windows.
# Without SDL2 that switch plays silence. Only this file gets the include folder: on
# the target it would compile every lifted source again.
find_package(SDL2 QUIET)
if(TARGET SDL2::SDL2)
    set_source_files_properties(rust_hooks.cpp PROPERTIES INCLUDE_DIRECTORIES
        "$<TARGET_PROPERTY:SDL2::SDL2,INTERFACE_INCLUDE_DIRECTORIES>")
    target_link_libraries(${PROJECT_NAME} PRIVATE $<LINK_ONLY:SDL2::SDL2>)
elseif(SDL2_FOUND)
    set_source_files_properties(rust_hooks.cpp PROPERTIES INCLUDE_DIRECTORIES "${SDL2_INCLUDE_DIRS}")
    target_link_libraries(${PROJECT_NAME} PRIVATE ${SDL2_LIBRARIES})
endif()
# For the same reason only this file sees the header of the SPURS jobs.
set_property(SOURCE rust_hooks.cpp APPEND PROPERTY INCLUDE_DIRECTORIES "${RUST_ROOT}/rust/shattered_spurs/include")

file(GLOB SPURS_JOBS CONFIGURE_DEPENDS "${PORT_GENERATED_DIR}/spurs_jobs/*/spu_recomp.c" "${PORT_GENERATED_DIR}/spurs_jobs/*.c")
list(APPEND SPU_SOURCES "${CMAKE_CURRENT_SOURCE_DIR}/audio_mixer_register.c" ${SPURS_JOBS})
target_sources(${PROJECT_NAME} PRIVATE ${SPURS_JOBS})
target_sources(${PROJECT_NAME} PRIVATE audio_mixer_register.c "${PORT_GENERATED_DIR}/fmod_dsp/spu_recomp.c")
if(APPLE)
  enable_language(OBJCXX)
  target_sources(${PROJECT_NAME} PRIVATE app_setup.mm input_map.mm button_art.mm picture_menu.mm cheats.mm)
  set_source_files_properties(app_setup.mm input_map.mm button_art.mm picture_menu.mm cheats.mm PROPERTIES COMPILE_OPTIONS "-fobjc-arc")
  target_link_libraries(${PROJECT_NAME} PRIVATE "-framework AppKit" "-framework Carbon" "-framework CoreText")
endif()
if(PORT_SDL2)
  target_sources(${PROJECT_NAME} PRIVATE app_sdl2.cpp input_sdl2.cpp platform_sdl2.cpp)
  target_compile_definitions(${PROJECT_NAME} PRIVATE PORT_SDL2)
  set(PLATFORM_LIB "${RUST_TARGET_DIR}/${RUST_PROFILE_DIR}/${CMAKE_STATIC_LIBRARY_PREFIX}shattered_platform${CMAKE_STATIC_LIBRARY_SUFFIX}")
  file(GLOB_RECURSE PLATFORM_SOURCES CONFIGURE_DEPENDS "${RUST_ROOT}/rust/shattered_platform/src/*.rs")
  add_custom_command(
      OUTPUT "${PLATFORM_LIB}"
      COMMAND "${CMAKE_COMMAND}" -E env ${RUST_ENV}
              "${CARGO_EXECUTABLE}" build --offline --locked ${RUST_PROFILE_ARGS}
              --package shattered_platform --manifest-path "${RUST_ROOT}/Cargo.toml"
      COMMAND "${CMAKE_COMMAND}" -E touch "${PLATFORM_LIB}"
      DEPENDS ${PLATFORM_SOURCES} "${RUST_ROOT}/Cargo.toml" "${RUST_ROOT}/Cargo.lock"
              "${RUST_ROOT}/rust/shattered_platform/Cargo.toml"
      COMMENT "Building the Rust code for the window and the folders"
      VERBATIM)
  add_custom_target(shattered_platform_build DEPENDS "${PLATFORM_LIB}")
  add_dependencies(${PROJECT_NAME} shattered_platform_build)
  target_link_libraries(${PROJECT_NAME} PRIVATE "${PLATFORM_LIB}")
  # SDL2 is required here. Its include folder goes to the files that use it only.
  if(TARGET SDL2::SDL2)
    set(_sdl2_include "$<TARGET_PROPERTY:SDL2::SDL2,INTERFACE_INCLUDE_DIRECTORIES>")
  elseif(SDL2_FOUND)
    set(_sdl2_include "${SDL2_INCLUDE_DIRS}")
  else()
    message(FATAL_ERROR "SDL2 not found. Pass its folder with -DCMAKE_PREFIX_PATH.")
  endif()
  set_source_files_properties(app_sdl2.cpp input_sdl2.cpp platform_sdl2.cpp PROPERTIES
      INCLUDE_DIRECTORIES "${RUST_ROOT}/rust/shattered_platform/include;${PS3RECOMP_VULKAN_INCLUDE_DIR};${_sdl2_include}")
  if(WIN32)
    # UTF-8 as the code page, long paths, sharp pixels.
    target_sources(${PROJECT_NAME} PRIVATE app.manifest)
    target_link_libraries(${PROJECT_NAME} PRIVATE shell32 ole32 ws2_32 userenv ntdll bcrypt advapi32 synchronization)
  endif()
endif()
option(PORT_LEVEL_WARP "Test builds: start any level and zone (testing/level_warp.cpp)" OFF)
if(PORT_LEVEL_WARP)
  target_sources(${PROJECT_NAME} PRIVATE testing/level_warp.cpp testing/stream_probe.cpp testing/send_probe.cpp)
  set_source_files_properties(main.cpp PROPERTIES COMPILE_DEFINITIONS PORT_LEVEL_WARP)
endif()
option(PORT_CHEATS_MENU "Build the testing cheats (cheats.cpp) in" ON)
if(NOT PORT_CHEATS_MENU)
  get_target_property(_srcs ${PROJECT_NAME} SOURCES)
  list(REMOVE_ITEM _srcs cheats.mm cheats.cpp)
  set_target_properties(${PROJECT_NAME} PROPERTIES SOURCES "${_srcs}")
elseif(PORT_SDL2)
  set_property(SOURCE app_sdl2.cpp APPEND PROPERTY COMPILE_DEFINITIONS PORT_CHEATS_MENU)
endif()

# The lifted SPU sources use bare #include "spu_context.h". Scope that include
# directory (and their flags) to those TUs alone: adding it to the whole target
# changes the compile command of every lifted PPU TU, and those are large enough
# that the needless rebuild is measured in tens of minutes.
#   SPU_USE_DISPATCH_MT -- route SPU_IB_DISPATCH through the musttail path.
#   -O2                 -- the target-wide -O1 exists for the huge PPU TUs; the
#                          SPU sources are small and decode-hot, so they get
#                          full optimization. The last -O on the line wins.
if(SPU_SOURCES)
    set_source_files_properties(${SPU_SOURCES} PROPERTIES
        INCLUDE_DIRECTORIES "${PS3RECOMP_DIR}/runtime/spu"
        COMPILE_DEFINITIONS SPU_USE_DISPATCH_MT)
    if(NOT MSVC OR CMAKE_CXX_COMPILER_ID MATCHES "Clang")
        set_source_files_properties(${SPU_SOURCES} PROPERTIES COMPILE_OPTIONS "-O2")
    endif()
endif()

# app.rc carries the icon, the version block and the manifest, and needs a
# resource compiler. Listing it as a source on a host that has none is not a
# link error, it is a "no rule to make" for a file nothing can consume.
if(WIN32 AND EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/app.rc")
    target_sources(${PROJECT_NAME} PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/app.rc")
endif()

target_include_directories(${PROJECT_NAME} PRIVATE
    "${RECOMP_DIR}"                            # the generated ppu_recomp.h
    "${PORT_GENERATED_DIR}"
    "${PS3RECOMP_DIR}/include"
    "${PS3RECOMP_DIR}/runtime/ppu"
    "${PS3RECOMP_DIR}/runtime/spu"
    "${PS3RECOMP_DIR}/runtime/memory"
    "${PS3RECOMP_DIR}/runtime/syscalls"
    "${PS3RECOMP_DIR}/runtime/platform"        # win32_compat.h and friends
    "${PS3RECOMP_DIR}/libs/video"
    "${CMAKE_CURRENT_SOURCE_DIR}"
)

target_link_libraries(${PROJECT_NAME} PRIVATE
    ps3recomp_runtime
)

# The runtime is C++, and on Apple also Objective-C. Letting CMake infer the
# link language from the generated C would leave the C++ standard library out.
set_target_properties(${PROJECT_NAME} PROPERTIES LINKER_LANGUAGE CXX)

# Windows system import libraries. dbghelp symbolizes crash-handler addresses
# against the PDB, user32 and gdi32 are what the backend's window and its GDI
# present are made of, and winmm is timeBeginPeriod. None of the four names
# anything a POSIX linker can find; the D3D12 backend's own imports come in
# through the #pragma comment(lib) in libs/video/rsx_d3d12_backend.c.
if(WIN32)
    target_link_libraries(${PROJECT_NAME} PRIVATE
        dbghelp
        user32
        gdi32
        winmm
    )
endif()

# ---------------------------------------------------------------------------
# Compiler-specific flags
# ---------------------------------------------------------------------------
if(MSVC AND CMAKE_CXX_COMPILER_ID MATCHES "Clang")
    # clang-cl: the options below in its spelling. -Wall would be every warning.
    target_compile_options(${PROJECT_NAME} PRIVATE
        /W3 -Wno-unused-parameter /clang:-fno-strict-aliasing /clang:-fwrapv
        $<$<NOT:$<CONFIG:Debug,Release,RelWithDebInfo,MinSizeRel>>:/clang:-O1>
    )
    target_compile_definitions(${PROJECT_NAME} PRIVATE _CRT_SECURE_NO_WARNINGS)
elseif(CMAKE_CXX_COMPILER_ID MATCHES "Clang|GNU")
    target_compile_options(${PROJECT_NAME} PRIVATE
        -Wall -Wextra -Wno-unused-parameter
        -fno-strict-aliasing
        # The lift spells PPC arithmetic as signed C arithmetic, which must wrap;
        # without this, clang exploits overflow UB (e.g. folds "x*x < 0" to false).
        -fwrapv
        # The target-wide -O1 the SPU note above relies on, for a build whose
        # configuration sets no optimisation level (no CMAKE_BUILD_TYPE, or one
        # CMake has no defaults for). Without it every lifted PPU TU compiled at
        # -O0: each static inline helper (ppc_rlw64, vmx_w, vm_read32_inl) is a
        # real call that spills to the stack, and those calls were most of the
        # PPU thread's profile. -O1 keeps the huge TUs' build time sane. Debug
        # and the optimised configurations keep their own levels.
        $<$<NOT:$<CONFIG:Debug,Release,RelWithDebInfo,MinSizeRel>>:-O1>
    )
elseif(MSVC)
    target_compile_options(${PROJECT_NAME} PRIVATE
        /W3 /wd4100 /wd4244 /wd4267
        /Zc:__cplusplus         # report correct __cplusplus value
        # ppu_recomp.h defines PPU_FENCE, the lowering of the guest's
        # sync/lwsync/eieio/isync, and in C that is <stdatomic.h>. The lifter
        # writes C++ by default, but --single-file writes ppu_recomp.c, and a
        # port that took it would not compile without this. The runtime's own
        # build already carries the same flag for the same reason.
        /experimental:c11atomics
    )
    target_compile_definitions(${PROJECT_NAME} PRIVATE
        _CRT_SECURE_NO_WARNINGS
    )
endif()

# The lifted translation units are machine-generated and can run to hundreds of
# thousands of lines each, so they get their own flags:
#
#   - warnings off. They are about generated code and nobody will act on them,
#     and at this volume they bury the diagnostics that matter.
#   - no floating-point contraction. arm64 fuses a multiply and an add by
#     default; a PPC fmadd is spelt as one where the lifter means one.
#   - /bigobj on MSVC. A single lifted file routinely passes the 65,536-section
#     limit of the default object format.
if(MSVC AND CMAKE_CXX_COMPILER_ID MATCHES "Clang")
    set_source_files_properties(${RECOMP_SOURCES} PROPERTIES
        COMPILE_OPTIONS "/w;/bigobj;/clang:-ffp-contract=off")
elseif(MSVC)
    set_source_files_properties(${RECOMP_SOURCES} PROPERTIES
        COMPILE_OPTIONS "/w;/bigobj")
else()
    set_source_files_properties(${RECOMP_SOURCES} PROPERTIES
        COMPILE_OPTIONS "-w;-ffp-contract=off")
endif()

# ---------------------------------------------------------------------------
# Build extensions (optional; see cmake/PortExtensions.cmake)
# ---------------------------------------------------------------------------
include("${CMAKE_CURRENT_SOURCE_DIR}/cmake/PortExtensions.cmake")
port_apply_extensions(${PROJECT_NAME})

# ---------------------------------------------------------------------------
# Install
# ---------------------------------------------------------------------------
install(TARGETS ${PROJECT_NAME} RUNTIME DESTINATION bin)

# ---------------------------------------------------------------------------
# The window launcher (macOS)
# ---------------------------------------------------------------------------
# A title that replaces its executable (sys_game_process_exitspawn, done by a
# port as an exec) loses its window with the old process image. The launcher
# holds the window for the whole session instead: it runs the port with
# PS3RECOMP_HOST_SURFACES set, the Metal backend renders into IOSurfaces it
# shares (libs/video/rsx_host_surface.h), and the image an exec brings up
# attaches to the same window again. One Objective-C file and no runtime
# library, so it builds in seconds:
#
#   ./MyGameRecomp_window [--title T] [--size WxH] -- ./MyGameRecomp <args>
if(APPLE)
    enable_language(OBJC)
    add_executable(${PROJECT_NAME}_window "${PS3RECOMP_DIR}/tools/host_window/host_window.m")
    target_include_directories(${PROJECT_NAME}_window PRIVATE "${PS3RECOMP_DIR}/libs/video")
    target_compile_definitions(${PROJECT_NAME}_window PRIVATE HOST_WINDOW_TITLE="${PROJECT_NAME}")
    target_compile_options(${PROJECT_NAME}_window PRIVATE -fobjc-arc -Wall -Wextra -Wno-unused-parameter)
    target_link_libraries(${PROJECT_NAME}_window PRIVATE
        "-framework AppKit" "-framework Metal" "-framework QuartzCore" "-framework IOSurface")
    install(TARGETS ${PROJECT_NAME}_window RUNTIME DESTINATION bin)
endif()
