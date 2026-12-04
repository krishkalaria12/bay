import ExpoModulesCore

/// `TidyNames` for the React Native app.
public class TidyNamesModule: Module {
  public func definition() -> ModuleDefinition {
    Name("BayTidyNames")

    Constant("available") { () -> Bool in TidyNames.available }

    AsyncFunction("suggest") { (filename: String, pageTitle: String, pageUrl: String) async -> String? in
      await TidyNames.suggest(filename: filename, pageTitle: pageTitle, pageUrl: pageUrl)
    }
  }
}
