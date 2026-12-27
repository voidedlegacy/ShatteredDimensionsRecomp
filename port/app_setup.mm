/* app_setup.mm -- what the .app does before the game starts.
 *
 * The bundle carries the recompiled code and the two images it was made from.
 * The 12 GB of game data stay where the player keeps their disc copy; saves,
 * the game's cache and the log live in ~/Library. */
#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <unistd.h>

static NSString* const kDisc = @"PS3_GAME";
static NSString* const kId = @"BLUS30499";

static NSString* game_dir(NSString* p)      /* the PS3_GAME folder in or at p, or nil */
{
    NSFileManager* fm = NSFileManager.defaultManager;
    for (NSString* c in @[p, [p stringByAppendingPathComponent:kDisc]]) {
        NSData* sfo = [NSData dataWithContentsOfFile:[c stringByAppendingPathComponent:@"PARAM.SFO"]];
        if (sfo && [sfo rangeOfData:[kId dataUsingEncoding:NSASCIIStringEncoding] options:0
                              range:NSMakeRange(0, sfo.length)].location != NSNotFound &&
            [fm fileExistsAtPath:[c stringByAppendingPathComponent:@"USRDIR/Data"]]) return c;
    }
    return nil;
}

static NSString* ask_for_game(void)
{
    for (;;) {
        NSOpenPanel* p = [NSOpenPanel openPanel];
        p.canChooseDirectories = YES; p.canChooseFiles = NO;
        p.message = @"Choose the PS3_GAME folder of your Spider-Man: Shattered Dimensions disc (BLUS30499).";
        p.prompt = @"Use This Folder";
        [NSApp activateIgnoringOtherApps:YES];
        if ([p runModal] != NSModalResponseOK) return nil;
        if (NSString* g = game_dir(p.URL.path)) return g;
        NSAlert* a = [NSAlert new];
        a.messageText = @"That folder doesn't hold the game";
        a.informativeText = @"It needs a PARAM.SFO for BLUS30499 and a USRDIR/Data folder.";
        [a runModal];
    }
}

static void add_menu(void)
{
    NSMenu* bar = [NSMenu new];
    NSMenuItem* appItem = [bar addItemWithTitle:@"" action:nil keyEquivalent:@""];
    NSMenu* app = [NSMenu new];
    [app addItemWithTitle:@"Quit Shattered Dimensions" action:@selector(terminate:) keyEquivalent:@"q"];
    appItem.submenu = app;
    NSMenuItem* viewItem = [bar addItemWithTitle:@"" action:nil keyEquivalent:@""];
    NSMenu* view = [[NSMenu alloc] initWithTitle:@"View"];
    NSMenuItem* fs = [view addItemWithTitle:@"Toggle Full Screen" action:@selector(toggleFullScreen:) keyEquivalent:@"f"];
    fs.keyEquivalentModifierMask = NSEventModifierFlagCommand | NSEventModifierFlagControl;
    viewItem.submenu = view;
    NSApp.mainMenu = bar;
}

/* Returns the EBOOT to run, or "" to quit. */
std::string port_app_setup(void)
{
    @autoreleasepool {
        NSBundle* b = NSBundle.mainBundle;
        NSString* eboot = [b pathForResource:@"EBOOT" ofType:@"elf"];
        NSString* logic = [b pathForResource:@"GameLogic" ofType:@"bin"];
        if (!eboot || !logic) return "";

        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        add_menu();

        NSFileManager* fm = NSFileManager.defaultManager;
        NSString* lib = NSSearchPathForDirectoriesInDomains(NSLibraryDirectory, NSUserDomainMask, YES)[0];
        NSString* home = [lib stringByAppendingPathComponent:@"Application Support/Shattered Dimensions"];
        NSString* vfs = [home stringByAppendingPathComponent:@"vfs"];
        [fm createDirectoryAtPath:[vfs stringByAppendingPathComponent:@"cache"]
            withIntermediateDirectories:YES attributes:nil error:nil];
        chdir(home.fileSystemRepresentation);

        NSString* log = [lib stringByAppendingPathComponent:@"Logs/Shattered Dimensions.log"];
        if (!isatty(2)) {
            /* keep the last session's log: after a freeze it is the evidence */
            rename(log.fileSystemRepresentation,
                   [lib stringByAppendingPathComponent:@"Logs/Shattered Dimensions (previous).log"].fileSystemRepresentation);
            freopen(log.fileSystemRepresentation, "w", stderr);
            dup2(2, 1);
        }

        /* The game folder: a link inside the vfs, checked every start. */
        NSString* link = [vfs stringByAppendingPathComponent:kDisc];
        if (!game_dir(link)) {
            NSString* g = nil;
            NSString* guess = [b objectForInfoDictionaryKey:@"PortGameFolder"];
            if (guess.length) g = game_dir(guess);
            if (!g) g = ask_for_game();
            if (!g) return "";
            if ([fm attributesOfItemAtPath:link error:nil].fileType == NSFileTypeSymbolicLink)
                [fm removeItemAtPath:link error:nil];
            [fm createSymbolicLinkAtPath:link withDestinationPath:g error:nil];
        }

        NSString* miss = [home stringByAppendingPathComponent:@"unrecompiled jobs"];   /* kept so they can be */
        [fm createDirectoryAtPath:miss withIntermediateDirectories:YES attributes:nil error:nil];
        setenv("SPU_DUMP_MISS", miss.fileSystemRepresentation, 0);
        setenv("PORT_GAMELOGIC", logic.fileSystemRepresentation, 1);
        setenv("PS3_VFS_ROOT", vfs.fileSystemRepresentation, 1);
        setenv("PS3_TITLE", "Spider-Man: Shattered Dimensions", 0);
        /* Shaders: the list that ships with the app and what this player's own
         * game has added to it, compiled in the background from the start. */
        NSString* shaders = [b pathForResource:@"Shaders" ofType:@"bin"];
        if (shaders) setenv("PS3RECOMP_METAL_PIPE_CACHE_BASE", shaders.fileSystemRepresentation, 0);
        setenv("PS3RECOMP_METAL_PIPE_CACHE", [home stringByAppendingPathComponent:@"shaders.bin"].fileSystemRepresentation, 0);

        /* No App Nap, no display sleep while the game runs. */
        static id activity;
        activity = [NSProcessInfo.processInfo
            beginActivityWithOptions:NSActivityUserInitiated | NSActivityLatencyCritical | NSActivityIdleDisplaySleepDisabled
                              reason:@"Playing"];
        return eboot.fileSystemRepresentation;
    }
}
