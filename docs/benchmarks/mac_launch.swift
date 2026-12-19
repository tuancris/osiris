import CoreGraphics
import Foundation

guard CommandLine.arguments.count >= 3 else { exit(2) }
let binary = URL(fileURLWithPath: CommandLine.arguments[1])
let project = URL(fileURLWithPath: CommandLine.arguments[2]).standardizedFileURL.path
print("launch,window_ms,footprint_3s_mib")
let fm = FileManager.default
for launch in 0..<5 {
    let scratch = fm.temporaryDirectory.appendingPathComponent("osiris-window-\(UUID().uuidString)")
    try fm.createDirectory(at: scratch, withIntermediateDirectories: true)
    defer { try? fm.removeItem(at: scratch) }
    let proc = Process()
    proc.executableURL = binary
    proc.arguments = [project]
    proc.environment = ProcessInfo.processInfo.environment.merging(["HOME": scratch.path, "OSIRIS_DATA_DIR": scratch.path]) { _, new in new }
    let start = DispatchTime.now().uptimeNanoseconds
    try proc.run()
    let pid = proc.processIdentifier
    defer {
        if proc.isRunning { proc.terminate() }
        proc.waitUntilExit()
    }
    var timeMs: Double?
    while proc.isRunning && DispatchTime.now().uptimeNanoseconds - start < 5_000_000_000 {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        if windows.contains(where: { ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 }) {
            timeMs = Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000
            break
        }
        Thread.sleep(forTimeInterval: 0.015)
    }
    guard let timeMs else { print("No visible window for PID \(pid)"); exit(1) }
    Thread.sleep(forTimeInterval: 3)
    var stats = rusage_info_v4()
    let result = withUnsafeMutablePointer(to: &stats) {
        $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
    }
    let mib = 1024.0 * 1024
    guard result == 0 else { exit(1) }
    print(String(format: "%d,%.1f,%.1f", Int32(launch + 1), timeMs, Double(stats.ri_phys_footprint) / mib))
}
