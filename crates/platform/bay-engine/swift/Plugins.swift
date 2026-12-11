import Foundation

/// Plugins' sandboxes (packages/chromium/macos/PluginPage.swift) for the plugin service (bay-app src/plugins): start,
/// stop and post, with what a page says as "plugins.message" and how it ended as "plugins.exit".
func registerPluginServices() {
  MacServices.on("plugins.start") { args, reply in
    guard let id = args["id"] as? String, PluginFolder.validId(id),
          let generation = args["generation"] as? UInt64, generation > 0 else { return reply(false) }
    PluginPages.pages.removeValue(forKey: id)?.stop()
    let page = PluginPage(id: id, message: { page, text in
      guard PluginPages.pages[id] === page else { return }
      MacServices.emit("plugins.message", ["id": id, "generation": generation, "message": text])
    }, ended: { page, reason in
      guard PluginPages.pages[id] === page else { return }
      PluginPages.pages.removeValue(forKey: id)
      page.stop()
      MacServices.emit("plugins.exit", ["id": id, "generation": generation, "reason": reason])
    })
    PluginPages.pages[id] = page
    page.load()
    reply(true)
  }
  MacServices.on("plugins.stop") { args, reply in
    if let id = args["id"] as? String, PluginFolder.validId(id) {
      PluginPages.pages.removeValue(forKey: id)?.stop()
    }
    reply(nil)
  }
  MacServices.on("plugins.post") { args, reply in
    if let id = args["id"] as? String, PluginFolder.validId(id), let message = args["message"] as? String,
       message.utf8.count <= 8 * 1024 * 1024 {
      PluginPages.pages[id]?.post(message)
    }
    reply(nil)
  }
}

private enum PluginPages {
  static var pages: [String: PluginPage] = [:]
}
