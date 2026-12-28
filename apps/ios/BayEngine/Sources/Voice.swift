// Voice search (B16): listens once through the on-device recogniser and resolves with the transcript, or null
// when there is nothing to type (speech or microphone denied, recogniser unavailable). Recognition is on-device
// wherever iOS does it (iOS 17+); Safari's dictation asks the same two permissions from the moment it's needed.
import Accelerate
import AVFAudio
import Speech

/// Allow time to start speaking, then finish after a pause in the microphone input.
struct VoiceSilence {
  private var quiet: Double = 0
  private var heardSound = false

  mutating func ended(level: Float, seconds: Double) -> Bool {
    if level > 0.01 {
      heardSound = true
      quiet = 0
    } else {
      quiet += seconds
    }
    return quiet >= (heardSound ? 1.5 : 8)
  }
}

final class BayVoice: NSObject {
  private static var busy = false
  private static var recognitionTask: SFSpeechRecognitionTask?
  private static var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
  private static var audioEngine: AVAudioEngine?

  /// Speech permission first, then the microphone — a refusal of either leaves the search card as it was.
  static func listen(completion: @escaping (String?) -> Void) {
    SFSpeechRecognizer.requestAuthorization { speechStatus in
      guard speechStatus == .authorized else {
        completion(nil)
        return
      }
      requestMicrophone { granted in
        guard granted else {
          completion(nil)
          return
        }
        DispatchQueue.main.async { start(completion: completion) }
      }
    }
  }

  /// Whether the microphone may be recorded: iOS 17 asks through AVAudioApplication, before that through the session.
  private static func requestMicrophone(_ done: @escaping (Bool) -> Void) {
    if #available(iOS 17, *) {
      AVAudioApplication.requestRecordPermission(completionHandler: done)
    } else {
      AVAudioSession.sharedInstance().requestRecordPermission(done)
    }
  }

  private static func start(completion: @escaping (String?) -> Void) {
    guard !busy else {
      completion(nil)
      return
    }

    busy = true

    guard
      let recognizer = SFSpeechRecognizer(locale: .current),
      recognizer.isAvailable
    else {
      busy = false
      completion(nil)
      return
    }

    let currentRequest = SFSpeechAudioBufferRecognitionRequest()
    let engine = AVAudioEngine()
    let session = AVAudioSession.sharedInstance()

    func restorePlayback() {
      try? session.setActive(false, options: .notifyOthersOnDeactivation)
      try? session.setCategory(.playback, mode: .default)
    }

    do {
      try session.setCategory(.playAndRecord, mode: .spokenAudio, options: [.defaultToSpeaker])
      try session.setActive(true)
    } catch {
      restorePlayback()
      busy = false
      completion(nil)
      return
    }

    recognitionRequest = currentRequest
    recognitionRequest?.shouldReportPartialResults = true

    // Where iOS supports it, recognition never leaves the device; nothing audible arrives from abroad.
    if #available(iOS 17, *), recognizer.supportsOnDeviceRecognition {
      recognitionRequest?.requiresOnDeviceRecognition = true
    }

    let inputNode = engine.inputNode
    let format = inputNode.outputFormat(forBus: 0)

    var recording = true
    func stopRecording() {
      guard recording else { return }
      recording = false
      engine.stop()
      inputNode.removeTap(onBus: 0)
      currentRequest.endAudio()
      restorePlayback()
    }

    var silence = VoiceSilence()
    var ended = false
    inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
      guard !ended else { return }
      currentRequest.append(buffer)
      guard let samples = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return }
      var level: Float = 0
      vDSP_rmsqv(samples, vDSP_Stride(buffer.stride), &level, vDSP_Length(buffer.frameLength))
      ended = silence.ended(level: level, seconds: Double(buffer.frameLength) / format.sampleRate)
      if ended {
        DispatchQueue.main.async {
          guard recognitionRequest === currentRequest else { return }
          stopRecording()
          recognitionTask?.finish()
        }
      }
    }

    let finish: (String?) -> Void = { text in
      guard recognitionRequest === currentRequest else { return }
      recognitionRequest = nil
      busy = false
      stopRecording()
      recognitionTask?.cancel()
      recognitionTask = nil
      audioEngine = nil

      DispatchQueue.main.async { completion(text) }
    }

    do {
      try engine.start()
    } catch {
      finish(nil)
      return
    }

    audioEngine = engine
    recognitionTask = recognizer.recognitionTask(with: currentRequest) { result, error in
      if let result, result.isFinal {
        finish(result.bestTranscription.formattedString)
      } else if error != nil {
        finish(nil)
      }
    }
  }
}
