import AudioCommon
import Foundation
import ParakeetASR
import Qwen3ASR
import StableAudio3MusicGen
import VoxCPM2TTS

// Protocol version 2, documented in contracts/engine-protocol.md.
// One JSON object per line in, one JSON object per line out. Requests are handled
// strictly in order; the model instance is not safe for concurrent calls.

let protocolVersion = 2
let workerVersion = "0.4.0"

// The model libraries may print progress to stdout. The protocol needs stdout
// clean, so the original stdout moves to a private descriptor and fd 1 is pointed
// at stderr before anything else runs.
let protocolFD = dup(STDOUT_FILENO)
dup2(STDERR_FILENO, STDOUT_FILENO)
let protocolOut = FileHandle(fileDescriptor: protocolFD, closeOnDealloc: false)

func emit(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return }
    protocolOut.write(data)
    protocolOut.write(Data([0x0A]))
}

func log(_ message: String) {
    FileHandle.standardError.write(Data(("[symsound-engine] " + message + "\n").utf8))
}

struct EngineError: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

func describe(_ error: Error) -> String {
    if let own = error as? EngineError { return own.description }
    let ns = error as NSError
    return ns.localizedDescription.isEmpty ? String(describing: error) : ns.localizedDescription
}

final class Worker {
    private var voxcpm2: VoxCPM2TTSModel?
    private var voxcpm2ModelId: String?
    // The listener and the aligner are small and load on first use.
    private var listener: Qwen3ASRModel?
    // A second, different listener for clips the first one does not hear as written.
    private var secondListener: ParakeetASRModel?
    private var aligner: Qwen3ForcedAligner?
    // Reference clips repeat for every sentence of a voice; decode each file once.
    private var references: [String: [Float]] = [:]
    // Music and sound effects. The client runs it in a worker of its own, never next to the voice.
    private var composer: StableAudio3MusicGen?
    // The port builds its transformer for one latent length, so another length means a new load.
    private var composerLength = 0

    func handle(_ request: [String: Any]) async -> [String: Any] {
        let op = request["op"] as? String ?? ""
        var reply: [String: Any] = ["op": op]
        if let id = request["id"] { reply["id"] = id }
        do {
            switch op {
            case "hello":
                reply["protocol"] = protocolVersion
                reply["worker_version"] = workerVersion
                reply["engines"] = [[
                    "id": "voxcpm2",
                    "sample_rate": 48000,
                    "default_model_id": VoxCPM2TTSModel.defaultModelId,
                    "features": ["zero_shot", "voice_design", "clone", "ultimate_clone", "style_instruct", "seed"],
                ] as [String: Any], [
                    "id": "sa3",
                    "sample_rate": 44100,
                    "channels": 2,
                    "default_model_id": StableAudio3Variant.mediumInt8.huggingFaceRepoId,
                    "variants": StableAudio3Variant.allCases.map(\.rawValue),
                    "features": ["music", "sfx", "seed", "variable_length"],
                ] as [String: Any]]
                reply["ops"] = ["hello", "load", "synth", "compose", "transcribe", "align", "unload", "shutdown"]
                reply["listeners"] = ["qwen3", "parakeet"]
            case "load":
                let started = Date()
                try await load(request)
                reply["load_ms"] = Int(Date().timeIntervalSince(started) * 1000)
                reply["model_id"] = voxcpm2ModelId ?? ""
            case "synth":
                for (key, value) in try await synth(request) { reply[key] = value }
            case "transcribe":
                for (key, value) in try await transcribe(request) { reply[key] = value }
            case "align":
                for (key, value) in try await align(request) { reply[key] = value }
            case "compose":
                for (key, value) in try await compose(request) { reply[key] = value }
            case "unload":
                voxcpm2?.unload()
                voxcpm2 = nil
                voxcpm2ModelId = nil
                listener?.unload()
                listener = nil
                secondListener?.unload()
                secondListener = nil
                aligner = nil
                composer = nil
                composerLength = 0
                references.removeAll()
            case "shutdown":
                break
            default:
                throw EngineError("unknown op: \(op)")
            }
            reply["ok"] = true
        } catch {
            reply["ok"] = false
            reply["error"] = describe(error)
        }
        return reply
    }

    private func requireEngine(_ request: [String: Any]) throws {
        let engine = request["engine"] as? String ?? "voxcpm2"
        guard engine == "voxcpm2" else { throw EngineError("unsupported engine: \(engine)") }
    }

    private func load(_ request: [String: Any]) async throws {
        try requireEngine(request)
        let modelId = request["model_id"] as? String ?? VoxCPM2TTSModel.defaultModelId
        if voxcpm2 != nil, voxcpm2ModelId == modelId { return }
        voxcpm2?.unload()
        voxcpm2 = nil
        let offline = request["offline"] as? Bool ?? false
        log("loading \(modelId) (offline: \(offline))")
        voxcpm2 = try await VoxCPM2TTSModel.fromPretrained(
            modelId: modelId,
            offlineMode: offline,
            progressHandler: { fraction, message in
                emit(["event": "progress", "op": "load", "fraction": fraction, "message": message])
            }
        )
        voxcpm2ModelId = modelId
    }

    private func reference(_ path: String) throws -> [Float] {
        let attributes = try FileManager.default.attributesOfItem(atPath: path)
        let stamp = (attributes[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        let size = (attributes[.size] as? NSNumber)?.int64Value ?? 0
        let key = "\(path)|\(stamp)|\(size)"
        if let cached = references[key] { return cached }
        let samples = try AudioFileLoader.load(url: URL(fileURLWithPath: path), targetSampleRate: 16000)
        guard !samples.isEmpty else { throw EngineError("reference audio is empty: \(path)") }
        references[key] = samples
        return samples
    }

    private func audio(_ request: [String: Any]) throws -> [Float] {
        guard let path = request["audio"] as? String, path.hasPrefix("/") else {
            throw EngineError("an absolute audio path is required")
        }
        let samples = try AudioFileLoader.load(url: URL(fileURLWithPath: path), targetSampleRate: 16000)
        guard !samples.isEmpty else { throw EngineError("audio is empty: \(path)") }
        return samples
    }

    /// Language names as the Qwen3 speech models write them.
    private func languageName(_ request: [String: Any]) -> String? {
        guard let language = request["language"] as? String, !language.isEmpty else { return nil }
        return language.prefix(1).uppercased() + language.dropFirst().lowercased()
    }

    private func transcribe(_ request: [String: Any]) async throws -> [String: Any] {
        let samples = try audio(request)
        let offline = request["offline"] as? Bool ?? false
        let which = request["listener"] as? String ?? "qwen3"
        let started: Date
        let text: String
        switch which {
        case "qwen3":
            if listener == nil {
                let modelId = request["model_id"] as? String ?? Qwen3ASRModel.defaultModelId
                log("loading \(modelId) (offline: \(offline))")
                listener = try await Qwen3ASRModel.fromPretrained(modelId: modelId, offlineMode: offline)
            }
            guard let model = listener else { throw EngineError("listener not loaded") }
            started = Date()
            text = model.transcribe(audio: samples, sampleRate: 16000, language: languageName(request))
        case "parakeet":
            if secondListener == nil {
                log("loading \(ParakeetASRModel.defaultModelId) (offline: \(offline))")
                secondListener = try await ParakeetASRModel.fromPretrained(offlineMode: offline)
            }
            guard let model = secondListener else { throw EngineError("listener not loaded") }
            // Parakeet takes ISO codes and guesses the language without one.
            let code: String? = switch (request["language"] as? String ?? "").lowercased() {
            case "german": "de"
            case "english": "en"
            default: nil
            }
            started = Date()
            text = try model.transcribeAudio(samples, sampleRate: 16000, language: code)
        default:
            throw EngineError("unknown listener: \(which)")
        }
        return [
            "text": text,
            "audio_seconds": Double(samples.count) / 16000,
            "listen_ms": Int(Date().timeIntervalSince(started) * 1000),
        ]
    }

    private func align(_ request: [String: Any]) async throws -> [String: Any] {
        let samples = try audio(request)
        guard let text = request["text"] as? String, !text.isEmpty else {
            throw EngineError("align needs the text that is spoken")
        }
        if aligner == nil {
            let offline = request["offline"] as? Bool ?? false
            log("loading forced aligner (offline: \(offline))")
            aligner = try await Qwen3ForcedAligner.fromPretrained(offlineMode: offline)
        }
        guard let model = aligner else { throw EngineError("aligner not loaded") }
        let words = model.align(
            audio: samples, text: text, sampleRate: 16000, language: languageName(request) ?? "English")
        return [
            "words": words.map { ["text": $0.text, "start": Double($0.startTime), "end": Double($0.endTime)] as [String: Any] },
        ]
    }

    private func synth(_ request: [String: Any]) async throws -> [String: Any] {
        try requireEngine(request)
        guard let text = request["text"] as? String,
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { throw EngineError("synth needs a non-empty text") }
        guard let out = request["out"] as? String, out.hasPrefix("/") else {
            throw EngineError("synth needs an absolute out path")
        }
        if voxcpm2 == nil { try await load(request) }
        guard let model = voxcpm2 else { throw EngineError("model not loaded") }

        let refAudio = try (request["ref_audio"] as? String).map(reference)
        let promptAudio = try (request["prompt_audio"] as? String).map(reference)
        let promptText = request["prompt_text"] as? String
        if (promptAudio == nil) != (promptText == nil) {
            throw EngineError("prompt_audio and prompt_text must be given together")
        }
        let seed = (request["seed"] as? NSNumber).map { $0.uint64Value }

        let started = Date()
        let audio = try await model.generateVoxCPM2(
            text: text,
            language: request["language"] as? String,
            maxTokens: request["max_tokens"] as? Int ?? 2000,
            minTokens: request["min_tokens"] as? Int ?? 2,
            refAudio: refAudio,
            promptText: promptText,
            promptAudio: promptAudio,
            inferenceTimesteps: request["timesteps"] as? Int ?? 10,
            cfgValue: (request["cfg_value"] as? NSNumber)?.floatValue ?? 2.0,
            instruct: request["instruct"] as? String,
            seed: seed
        )
        let synthMs = Int(Date().timeIntervalSince(started) * 1000)
        guard !audio.isEmpty else { throw EngineError("model returned no audio") }

        // Write beside the target and rename, so the core never reads a half file.
        let target = URL(fileURLWithPath: out)
        let partial = target.appendingPathExtension("partial")
        try WAVWriter.write(samples: audio, sampleRate: model.sampleRate, to: partial)
        _ = try? FileManager.default.removeItem(at: target)
        try FileManager.default.moveItem(at: partial, to: target)

        return [
            "out": out,
            "sample_rate": model.sampleRate,
            "samples": audio.count,
            "audio_seconds": Double(audio.count) / Double(model.sampleRate),
            "synth_ms": synthMs,
        ]
    }

    /// Music or a sound effect from a description, written as 32 bit float stereo so the client
    /// can set the loudness without clipping what the model returned above full scale.
    private func compose(_ request: [String: Any]) async throws -> [String: Any] {
        let engine = request["engine"] as? String ?? "sa3"
        guard engine == "sa3" else { throw EngineError("unsupported engine for compose: \(engine)") }
        guard let text = request["text"] as? String,
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { throw EngineError("compose needs a non-empty text") }
        guard let out = request["out"] as? String, out.hasPrefix("/") else {
            throw EngineError("compose needs an absolute out path")
        }
        let name = request["variant"] as? String ?? StableAudio3Variant.mediumInt8.rawValue
        guard let variant = StableAudio3Variant(rawValue: name) else {
            throw EngineError("unknown variant: \(name)")
        }
        let seconds = (request["seconds"] as? NSNumber)?.floatValue ?? 30
        guard seconds >= 0.5, seconds <= 384 else { throw EngineError("seconds must be between 0.5 and 384") }
        let length = StableAudio3MusicGen.computeTLat(seconds: seconds)
        if composer == nil || composer?.variant != variant || composerLength != length {
            composer = nil
            log("loading \(variant.huggingFaceRepoId) for \(seconds) s")
            composer = try await StableAudio3MusicGen.fromPretrained(
                variant: variant,
                tLatHint: length,
                progressHandler: { fraction in
                    emit(["event": "progress", "op": "compose", "fraction": fraction, "message": "Loading the sound model"])
                }
            )
        }
        guard let model = composer else { throw EngineError("sound model not loaded") }
        composerLength = length
        let params = StableAudio3GenerationParams(
            seconds: seconds,
            steps: request["steps"] as? Int ?? 8,
            cfgScale: (request["cfg"] as? NSNumber)?.floatValue ?? 1.0,
            seed: (request["seed"] as? NSNumber).map { $0.uint64Value }
        )
        let started = Date()
        let audio = model.generate(prompt: text, params: params)
        let synthMs = Int(Date().timeIntervalSince(started) * 1000)
        let frames = min(audio.left.count, audio.right.count)
        guard frames > 0 else { throw EngineError("model returned no audio") }

        let target = URL(fileURLWithPath: out)
        let partial = target.appendingPathExtension("partial")
        try writeFloatStereo(left: audio.left, right: audio.right, sampleRate: 44100, to: partial)
        _ = try? FileManager.default.removeItem(at: target)
        try FileManager.default.moveItem(at: partial, to: target)
        return [
            "out": out,
            "sample_rate": 44100,
            "channels": 2,
            "samples": frames,
            "audio_seconds": Double(frames) / 44100,
            "synth_ms": synthMs,
            "model_id": variant.huggingFaceRepoId,
        ]
    }
}

/// WAV with IEEE float samples (format 3), interleaved stereo.
func writeFloatStereo(left: [Float], right: [Float], sampleRate: Int, to url: URL) throws {
    let frames = min(left.count, right.count)
    let dataSize = frames * 2 * 4
    var data = Data(capacity: 44 + dataSize)
    func u32(_ value: UInt32) { withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) } }
    func u16(_ value: UInt16) { withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) } }
    data.append(contentsOf: "RIFF".utf8); u32(UInt32(36 + dataSize)); data.append(contentsOf: "WAVE".utf8)
    data.append(contentsOf: "fmt ".utf8); u32(16); u16(3); u16(2)
    u32(UInt32(sampleRate)); u32(UInt32(sampleRate * 8)); u16(8); u16(32)
    data.append(contentsOf: "data".utf8); u32(UInt32(dataSize))
    for i in 0..<frames {
        withUnsafeBytes(of: left[i].bitPattern.littleEndian) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: right[i].bitPattern.littleEndian) { data.append(contentsOf: $0) }
    }
    try data.write(to: url)
}

let worker = Worker()
emit(["event": "ready", "protocol": protocolVersion, "worker_version": workerVersion])

while let line = readLine(strippingNewline: true) {
    let trimmed = line.trimmingCharacters(in: .whitespaces)
    if trimmed.isEmpty { continue }
    guard let data = trimmed.data(using: .utf8),
          let request = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    else {
        emit(["ok": false, "error": "request is not a JSON object"])
        continue
    }
    let reply = await worker.handle(request)
    emit(reply)
    if request["op"] as? String == "shutdown" { break }
}
