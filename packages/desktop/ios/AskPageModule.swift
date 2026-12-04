import ExpoModulesCore

/// `AskPage` for the React Native app.
public class AskPageModule: Module {
  public func definition() -> ModuleDefinition {
    Name("BayAskPage")

    Function("status") { () -> String in AskPage.status() }

    AsyncFunction("ask") { (title: String, url: String, text: String, question: String) async -> String? in
      await AskPage.ask(title: title, url: url, text: text, question: question)
    }
  }
}
