// Plugins: the plugins folder and the files a plugin's sandbox may read, by bay-plugins (packages/rust/bay-plugins),
// which Windows and Linux share (engine desktop/plugins.cc). PluginsModule.swift runs the sandboxes.

#import "NNCoreServices.h"

#include "bay_plugins.h"

@implementation NNCorePlugins

+ (NSDictionary<NSString *, id> *)file:(NSString *)path ofPlugin:(NSString *)pluginId in:(NSString *)root {
  BayPluginFile *file = bay_plugins_file(root.fileSystemRepresentation, pluginId.UTF8String, path.UTF8String);
  if (!file) return nil;
  NSData *data = [NSData dataWithBytes:file->data length:file->len];
  NSString *mime = @(file->mime);
  bay_plugins_file_free(file);
  return @{@"data" : data, @"mime" : mime};
}

+ (NSString *)contentSecurityPolicy {
  return @(bay_plugins_csp());
}

@end
