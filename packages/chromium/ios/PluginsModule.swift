import AppKit
import ExpoModulesCore
import WebKit

// Plugins (apps/browser lib/plugins): folders with a manifest and a script, which bay-plugins (packages/rust/bay-plugins,
// through NNCorePlugins.mm) checks, copies into the plugins folder and serves. Windows and Linux: engine
// webui/plugins.cc.
//
// Each plugin runs in a WebKit page of its own at bay-plugin://<id>/__bay/host.html: out of process, in WebKit's
// sandboxed web content process, with a website data store of its own that never touches the disk. The page reads
// only its plugin's files, under bay-plugins' content security policy (no network: it fetches through Bay, which
// checks its manifest), and can't navigate away or open windows. It talks to the app through the "bay" message
// handler (onMessage) and window.__bayDeliver (post).

public class PluginsModule: Module {
  private var pages: [String: PluginPage] = [:]
  private static let disk = DispatchQueue(label: "bay.plugins", qos: .userInitiated)

  fileprivate func pageEnded(_ id: String, reason: String) {
    guard let page = pages.removeValue(forKey: id) else { return }
    page.stop()
    sendEvent("onExit", ["id": id, "reason": reason])
  }

  public func definition() -> ModuleDefinition {
    Name("BayPlugins")
    Events("onMessage", "onExit")

    OnDestroy {
      for page in self.pages.values { page.stop() }
      self.pages.removeAll()
    }

    AsyncFunction("list") { () -> String in
      NNCorePlugins.list(root: try PluginFolder.root().path)
    }.runOnQueue(Self.disk)

    AsyncFunction("install") { (promise: Promise) in
      let panel = NSOpenPanel()
      panel.canChooseFiles = false
      panel.canChooseDirectories = true
      panel.allowsMultipleSelection = false
      panel.message = "Choose a plugin's folder: the one with its manifest.json. Bay keeps a copy of it."
      panel.prompt = "Add Plugin"
      panel.begin { result in
        guard result == .OK, let source = panel.url else { return promise.resolve(nil) }
        Self.disk.async {
          do { promise.resolve(NNCorePlugins.install(source: source.path, root: try PluginFolder.root().path)) }
          catch { promise.reject("ERR_PLUGINS", error.localizedDescription) }
        }
      }
    }.runOnQueue(.main)

    AsyncFunction("remove") { (id: String) -> Bool in
      guard PluginFolder.validId(id) else { return false }
      return NNCorePlugins.remove(id: id, root: try PluginFolder.root().path)
    }.runOnQueue(Self.disk)

    AsyncFunction("reveal") {
      NSWorkspace.shared.open(try PluginFolder.root())
    }.runOnQueue(.main)

    AsyncFunction("start") { (id: String) -> Bool in
      guard PluginFolder.validId(id) else { return false }
      self.pages.removeValue(forKey: id)?.stop()
      let page = PluginPage(id: id, message: { [weak self] page, text in
        guard let self, self.pages[id] === page else { return }
        self.sendEvent("onMessage", ["id": id, "message": text])
      }, ended: { [weak self] page, reason in
        guard let self, self.pages[id] === page else { return }
        self.pageEnded(id, reason: reason)
      })
      self.pages[id] = page
      page.load()
      return true
    }.runOnQueue(.main)

    AsyncFunction("stop") { (id: String) in
      self.pages.removeValue(forKey: id)?.stop()
    }.runOnQueue(.main)

    AsyncFunction("post") { (id: String, message: String) in
      self.pages[id]?.post(message)
    }.runOnQueue(.main)
  }
}
