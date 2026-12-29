// Test with disposable folders and the test executable's own signature. Never open a Keychain.
#import "../macos/NNProfileSecurity.h"
#include <cassert>

using namespace nncore_host;

static void TestLaunchPolicy() {
  auto release = [] { return true; };
  auto development = [] { return false; };
  const char *markers[] = {"BAY_BACKGROUND", "BAY_TEST_REAUTH", "BAY_TEST_TELEMETRY_ENDPOINT",
                           "BAY_SPIKE_ENGINE_CHECK", "BAY_DEV_RENDER_HIDDEN", "CFFIXED_USER_HOME"};
  for (auto name : markers) unsetenv(name);
  assert(SelectProfile(nullptr, release) == ProfileMode::Installed);
  assert(SelectProfile(nullptr, development) == ProfileMode::Denied);
  assert(SelectProfile(nullptr) == ProfileMode::Denied);
  assert(SelectProfile("", release) == ProfileMode::Denied);
  assert(SelectProfile("data", development) == ProfileMode::Scratch);
  assert(SelectProfile("/tmp/custom", release) == ProfileMode::Scratch);
  for (auto name : markers) {
    setenv(name, "1", 1);
    assert(SelectProfile(nullptr, release) == ProfileMode::Denied);
    assert(SelectProfile("data", release) == ProfileMode::Scratch);
    unsetenv(name);
  }
}

static void TestArguments() {
  setenv("BAY_REMOTE_DEBUGGING_PORT", "9222", 1);
  setenv("BAY_CHROMIUM_SWITCHES",
         "--user-data-dir=/other --load-extension=/fixture --enable-features=Added --use-fake-ui-for-media-stream", 1);
  const char *argv[] = {"Bay", "--user-data-dir=/override", "  -user-data-dir=/other  ", "-NSAppSleepDisabled", "YES",
                        "--remote-debugging-pipe", "--auto-accept-camera-and-microphone-capture", "--", "url"};
  auto launch = [&](ProfileMode mode) {
    std::vector<std::string> extra = {"--user-data-dir=/selected", "--enable-features=Host"};
    auto args = LaunchArguments(mode, extra, std::size(argv), argv);
    return std::vector<std::string>(args.begin(), args.end());
  };
  assert(launch(ProfileMode::Denied).empty());
  assert(launch(ProfileMode::Installed) == std::vector<std::string>({
      "Bay", "--user-data-dir=/selected", "--enable-features=Host"}));
  setenv("BAY_BACKGROUND", "1", 1);
  assert(launch(ProfileMode::Scratch) == std::vector<std::string>({
      "Bay", "--user-data-dir=/selected", "--enable-features=Host,Added", "--use-mock-keychain",
      "--remote-debugging-port=9222", "--remote-allow-origins=*", "--load-extension=/fixture",
      "--remote-debugging-pipe", "--", "url"}));
  assert(OverridesDataDirectory(" -user-data-dir  "));
  assert(OverridesDataDirectory("--user-data-dir"));
  assert(!OverridesDataDirectory("https://example.org/?--user-data-dir"));
}

static void TestDirectories(NSString *root) {
  NSFileManager *fm = NSFileManager.defaultManager;
  NSString *real = [root stringByAppendingPathComponent:@"Library/Application Support/Installed/Chromium"];
  NSString *scratch = [root stringByAppendingPathComponent:@"Scratch/Chromium"];
  NSString *alias = [root stringByAppendingPathComponent:@"Alias"];
  assert([fm createDirectoryAtPath:scratch withIntermediateDirectories:YES attributes:nil error:nil]);
  assert(InstalledPathAllowed(real));
  assert(SeparateScratchDirectory(scratch, real));
  assert([fm createDirectoryAtPath:real withIntermediateDirectories:YES attributes:nil error:nil]);
  assert(SeparateScratchDirectory(scratch, real));
  assert(!SeparateScratchDirectory(real, real));
  assert([fm createSymbolicLinkAtPath:alias withDestinationPath:real error:nil]);
  assert(!SeparateScratchDirectory(alias, real));

  // Model Chromium's parsed mode and final DIR_USER_DATA independently of the launch arguments.
  char resolved[PATH_MAX];
  assert(realpath(real.fileSystemRepresentation, resolved));
  real = [NSString stringWithUTF8String:resolved];
  assert(realpath(scratch.fileSystemRepresentation, resolved));
  scratch = [NSString stringWithUTF8String:resolved];
  assert(AllowKeyProvider(ProfileMode::Installed, real, real, real, false));
  assert(!AllowKeyProvider(ProfileMode::Installed, real, real, real, true));
  assert(!AllowKeyProvider(ProfileMode::Installed, real, scratch, scratch, false));
  assert(!AllowKeyProvider(ProfileMode::Scratch, real, alias, real, true));
  assert(!AllowKeyProvider(ProfileMode::Installed, real, real, scratch, false));
  assert(!AllowKeyProvider(ProfileMode::Installed, real, real, nil, false));
  assert(!AllowKeyProvider(ProfileMode::Denied, real, real, real, false));
  assert(AllowKeyProvider(ProfileMode::Scratch, real, scratch, scratch, true));
  assert(!AllowKeyProvider(ProfileMode::Scratch, real, scratch, scratch, false));
  assert(!AllowKeyProvider(ProfileMode::Scratch, real, scratch, real, true));
  assert(!AllowKeyProvider(ProfileMode::Scratch, real, scratch, real, false));

  // Neither the installed root nor its Chromium child may redirect to custom data.
  assert([fm removeItemAtPath:real error:nil]);
  assert([fm createSymbolicLinkAtPath:real withDestinationPath:scratch error:nil]);
  assert(!InstalledPathAllowed(real));
  assert(!AllowKeyProvider(ProfileMode::Installed, real, real, scratch, false));
  assert([fm removeItemAtPath:real.stringByDeletingLastPathComponent error:nil]);
  assert([fm createSymbolicLinkAtPath:real.stringByDeletingLastPathComponent
                  withDestinationPath:scratch.stringByDeletingLastPathComponent error:nil]);
  assert(!InstalledPathAllowed(real));
  assert(!AllowKeyProvider(ProfileMode::Installed, real, real, scratch, false));
  NSString *support = real.stringByDeletingLastPathComponent.stringByDeletingLastPathComponent;
  assert([fm removeItemAtPath:support error:nil]);
  assert([fm createSymbolicLinkAtPath:support withDestinationPath:root error:nil]);
  assert(!InstalledPathAllowed(real));
}

int main(int argc, char **argv) {
  @autoreleasepool {
    assert(!IsBayRelease());
    SecRequirementRef requirement = BayReleaseRequirement();
    assert(requirement);
    if (argc == 2) {
      SecStaticCodeRef release = nullptr;
      NSURL *url = [NSURL fileURLWithPath:@(argv[1])];
      assert(SecStaticCodeCreateWithPath((__bridge CFURLRef)url, kSecCSDefaultFlags, &release) == errSecSuccess);
      assert(SecStaticCodeCheckValidity(release, kSecCSDefaultFlags, requirement) == errSecSuccess);
      CFRelease(release);
    }
    CFRelease(requirement);
    TestLaunchPolicy();
    TestArguments();
    NSString *root = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    TestDirectories(root);
    assert([NSFileManager.defaultManager removeItemAtPath:root error:nil]);
  }
}
