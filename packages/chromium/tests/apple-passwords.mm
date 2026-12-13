// Offline registration checks. Never start a password manager or read a profile.
#include "../macos/NNNativeMessaging.mm"
#include <cassert>

int main() {
  @autoreleasepool {
    using nn::nativemessaging::HasApplePasswordsHost;
    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    NSFileManager *fm = NSFileManager.defaultManager;
    assert([fm createDirectoryAtPath:dir withIntermediateDirectories:NO attributes:nil error:nil]);
    NSString *path = [dir stringByAppendingPathComponent:@"com.apple.passwordmanager.json"];
    assert(!HasApplePasswordsHost(dir));
    assert([@"invalid json" writeToFile:path atomically:YES encoding:NSUTF8StringEncoding error:nil]);
    assert(!HasApplePasswordsHost(dir));

    NSDictionary *valid = @{
      @"name": @"com.apple.passwordmanager",
      @"path": @"/usr/bin/true",
      @"type": @"stdio",
      @"allowed_origins": @[@"chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/"],
    };
    auto write = ^(NSDictionary *overrides) {
      NSMutableDictionary *manifest = valid.mutableCopy;
      [manifest addEntriesFromDictionary:overrides];
      NSData *bytes = [NSJSONSerialization dataWithJSONObject:manifest options:0 error:nil];
      assert([bytes writeToFile:path atomically:YES]);
    };
    write(@{});
    assert(HasApplePasswordsHost(dir));
    for (NSDictionary *change in @[
      @{@"name": @"other"}, @{@"type": @"other"}, @{@"path": @"relative"},
      @{@"path": [dir stringByAppendingPathComponent:@"missing"]},
      @{@"allowed_origins": @[@"chrome-extension://other/"]},
    ]) {
      write(change);
      assert(!HasApplePasswordsHost(dir));
    }
    assert([fm removeItemAtPath:dir error:nil]);
  }
}
