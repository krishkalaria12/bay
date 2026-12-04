import Foundation

/// A deleted space's engine data, from both engines (nativeModule.ts deleteProfileData): "profiles.deleteData" answers
/// `{remaining}`, the kinds of data that couldn't be deleted (none when it all went).
func registerProfileServices() {
  MacServices.on("profiles.deleteData") { args, reply in
    let profile = args["profile"] as? String ?? ""
    NNCoreHost.deleteProfileData(profile) { chromium in
      // WebKit's stores are the main thread's.
      DispatchQueue.main.async {
        WebKitHub.shared.deleteProfileData(profile) { webkit in
          reply(["remaining": chromium + (webkit ? [] : ["WebKit data"])])
        }
      }
    }
  }
}
