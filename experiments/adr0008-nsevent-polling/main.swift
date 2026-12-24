import AppKit
import ApplicationServices
import Darwin
import Foundation

struct PollRateResult: Codable {
    let variant: String
    let target_hz: Int
    let timer_mode: String
    let duration_secs: Double
    let samples: Int
    let achieved_hz: Double
    let interval_p50_ms: Double
    let interval_p95_ms: Double
    let interval_p99_ms: Double
    let interval_max_ms: Double
    let jitter_p95_ms: Double
    let process_cpu_pct: Double
    let user_cpu_ms: Double
    let sys_cpu_ms: Double
    let cursor_reads_ok: Int
    let position_changes: Int
}

struct PermissionProbe: Codable {
    let ax_is_process_trusted: Bool
    let cg_preflight_listen_event_access: Bool
    let cg_preflight_post_event_access: Bool
    let cg_event_tap_mouse_created: Bool
    let cg_event_tap_key_created: Bool
    let cg_event_tap_events_received: Int
    let nsevent_global_mouse_monitor_registered: Bool
    let nsevent_global_key_monitor_registered: Bool
    let nsevent_mouse_location_readable: Bool
    let nsevent_pressed_mouse_buttons_readable: Bool
    let nscursor_current_system_readable: Bool
    let cg_button_state_readable: Bool
    let nsevent_mouse_events_received: Int
    let nsevent_key_events_received: Int
    let nsevent_click_events_received: Int
    let passive_listen_secs: Double
}

struct ClockSyncCheck: Codable {
    let samples: Int
    let max_drift_us_vs_uptime: Double
    let mach_timebase_numer: UInt32
    let mach_timebase_denom: UInt32
}

struct Adr0008Report: Codable {
    let hardware: String
    let macos_version: String
    let permission_probe: PermissionProbe
    let clock_sync: ClockSyncCheck
    let poll_benchmarks: [PollRateResult]
}

var timebaseInfo = mach_timebase_info_data_t()

@inline(__always)
func nowUs() -> Int64 {
    let ticks = mach_continuous_time()
    let ns = (UInt128(ticks) * UInt128(timebaseInfo.numer)) / UInt128(timebaseInfo.denom)
    return Int64(ns / 1000)
}

func rusageTimes() -> (user: Double, sys: Double) {
    var ru = rusage()
    if getrusage(RUSAGE_SELF, &ru) == 0 {
        let u = Double(ru.ru_utime.tv_sec) + Double(ru.ru_utime.tv_usec) / 1e6
        let s = Double(ru.ru_stime.tv_sec) + Double(ru.ru_stime.tv_usec) / 1e6
        return (u, s)
    }
    return (0, 0)
}

func percentile(_ sorted: [Double], _ p: Double) -> Double {
    guard !sorted.isEmpty else { return 0 }
    let idx = min(sorted.count - 1, max(0, Int((Double(sorted.count - 1) * p).rounded())))
    return sorted[idx]
}

func shellOut(_ path: String, _ args: [String]) -> String {
    let proc = Process()
    proc.executableURL = URL(fileURLWithPath: path)
    proc.arguments = args
    let pipe = Pipe()
    proc.standardOutput = pipe
    proc.standardError = Pipe()
    do {
        try proc.run()
        proc.waitUntilExit()
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        return String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "unknown"
    } catch {
        return "unknown"
    }
}

func runPollBenchmark(variant: String, targetHz: Int, durationSecs: Double, timerMode: String) -> PollRateResult {
    let periodNs = UInt64(1_000_000_000 / targetHz)
    let targetPeriodMs = 1000.0 / Double(targetHz)
    var intervalsMs: [Double] = []
    intervalsMs.reserveCapacity(Int(Double(targetHz) * durationSecs) + 64)

    var lastUs = nowUs()
    var lastPos = NSEvent.mouseLocation
    var posChanges = 0
    var cursorOk = 0
    var tickCount = 0

    let (u0, s0) = rusageTimes()
    let wallStartUs = nowUs()
    let endWallUs = wallStartUs + Int64(durationSecs * 1_000_000.0)

    func sampleTick() {
        tickCount += 1
        let pos = NSEvent.mouseLocation
        if pos.x != lastPos.x || pos.y != lastPos.y {
            posChanges += 1
            lastPos = pos
        }
        let _ = NSEvent.pressedMouseButtons

        if variant == "pos_buttons_cursor_meta" {
            if let cur = NSCursor.currentSystem {
                let _ = cur.hotSpot
                let _ = cur.image.size
                cursorOk += 1
            }
        } else if variant == "pos_buttons_cursor_10hz" {
            let stride = max(1, targetHz / 10)
            if tickCount % stride == 0, let cur = NSCursor.currentSystem {
                let _ = cur.hotSpot
                let _ = cur.image.size
                cursorOk += 1
            }
        } else if variant == "pos_buttons_cursor_tiff" {
            if let cur = NSCursor.currentSystem {
                let _ = cur.image.tiffRepresentation?.count
                cursorOk += 1
            }
        }
    }

    if timerMode == "dispatch_source_timer" {
        let sem = DispatchSemaphore(value: 0)
        let q = DispatchQueue(label: "adr0008.\(variant).\(targetHz)", qos: .userInteractive)
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: q)
        let leewayNs = min(periodNs / 8, 500_000)
        timer.schedule(deadline: .now(), repeating: .nanoseconds(Int(periodNs)), leeway: .nanoseconds(Int(leewayNs)))
        timer.setEventHandler {
            let t = nowUs()
            if t >= endWallUs {
                timer.cancel()
                sem.signal()
                return
            }
            intervalsMs.append(Double(t - lastUs) / 1000.0)
            lastUs = t
            sampleTick()
        }
        timer.resume()
        sem.wait()
    } else {
        // Deadline-compensated nanosleep (drift-free).
        var nextDeadlineUs = wallStartUs + Int64(periodNs / 1000)
        while true {
            let now = nowUs()
            let remUs = nextDeadlineUs - now
            if remUs > 0 {
                var ts = timespec(tv_sec: Int(remUs / 1_000_000), tv_nsec: Int((remUs % 1_000_000) * 1000))
                nanosleep(&ts, nil)
            }
            let t = nowUs()
            if t >= endWallUs {
                break
            }
            intervalsMs.append(Double(t - lastUs) / 1000.0)
            lastUs = t
            nextDeadlineUs += Int64(periodNs / 1000)
            if nextDeadlineUs < t {
                nextDeadlineUs = t + Int64(periodNs / 1000)
            }
            sampleTick()
        }
    }

    let wallElapsed = Double(nowUs() - wallStartUs) / 1_000_000.0
    let (u1, s1) = rusageTimes()
    let userMs = (u1 - u0) * 1000.0
    let sysMs = (s1 - s0) * 1000.0
    let cpuPct = ((u1 - u0) + (s1 - s0)) / max(wallElapsed, 1e-6) * 100.0

    let valid = intervalsMs.count > 1 ? Array(intervalsMs.dropFirst()) : intervalsMs
    let sorted = valid.sorted()
    let jitters = valid.map { abs($0 - targetPeriodMs) }.sorted()

    return PollRateResult(
        variant: variant,
        target_hz: targetHz,
        timer_mode: timerMode,
        duration_secs: wallElapsed,
        samples: valid.count,
        achieved_hz: Double(valid.count) / max(wallElapsed, 1e-6),
        interval_p50_ms: percentile(sorted, 0.50),
        interval_p95_ms: percentile(sorted, 0.95),
        interval_p99_ms: percentile(sorted, 0.99),
        interval_max_ms: sorted.last ?? 0,
        jitter_p95_ms: percentile(jitters, 0.95),
        process_cpu_pct: cpuPct,
        user_cpu_ms: userMs,
        sys_cpu_ms: sysMs,
        cursor_reads_ok: cursorOk,
        position_changes: posChanges
    )
}

func checkClockSync() -> ClockSyncCheck {
    var maxDriftUs = 0.0
    let baseMach = nowUs()
    let baseUp = ProcessInfo.processInfo.systemUptime * 1_000_000.0
    for _ in 0..<20 {
        usleep(10_000)
        let dMach = Double(nowUs() - baseMach)
        let dUp = ProcessInfo.processInfo.systemUptime * 1_000_000.0 - baseUp
        maxDriftUs = max(maxDriftUs, abs(dMach - dUp))
    }
    return ClockSyncCheck(
        samples: 20,
        max_drift_us_vs_uptime: maxDriftUs,
        mach_timebase_numer: timebaseInfo.numer,
        mach_timebase_denom: timebaseInfo.denom
    )
}

mach_timebase_info(&timebaseInfo)

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

let axTrusted = AXIsProcessTrusted()
let listenAccess = CGPreflightListenEventAccess()
let postAccess = CGPreflightPostEventAccess()

var cgTapEvents = 0
let tapMouseMask: CGEventMask =
    (1 << CGEventType.leftMouseDown.rawValue)
    | (1 << CGEventType.leftMouseUp.rawValue)
    | (1 << CGEventType.rightMouseDown.rawValue)
    | (1 << CGEventType.mouseMoved.rawValue)
    | (1 << CGEventType.scrollWheel.rawValue)
let tapKeyMask: CGEventMask = (1 << CGEventType.keyDown.rawValue)

let tapCallback: CGEventTapCallBack = { _, _, event, refcon in
    if let ptr = refcon {
        ptr.assumingMemoryBound(to: Int.self).pointee += 1
    }
    return Unmanaged.passUnretained(event)
}

let cgMouseTap = withUnsafeMutablePointer(to: &cgTapEvents) { ptr in
    CGEvent.tapCreate(
        tap: .cgSessionEventTap,
        place: .headInsertEventTap,
        options: .listenOnly,
        eventsOfInterest: tapMouseMask,
        callback: tapCallback,
        userInfo: ptr
    )
}
let cgKeyTap = withUnsafeMutablePointer(to: &cgTapEvents) { ptr in
    CGEvent.tapCreate(
        tap: .cgSessionEventTap,
        place: .headInsertEventTap,
        options: .listenOnly,
        eventsOfInterest: tapKeyMask,
        callback: tapCallback,
        userInfo: ptr
    )
}
var cgTapSource: CFRunLoopSource? = nil
if let tap = cgMouseTap {
    cgTapSource = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
    if let src = cgTapSource {
        CFRunLoopAddSource(CFRunLoopGetCurrent(), src, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
    }
}

var nsMouseEvents = 0
var nsClickEvents = 0
var nsKeyEvents = 0

let mouseMask: NSEvent.EventTypeMask = [
    .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp,
    .otherMouseDown, .otherMouseUp, .scrollWheel, .mouseMoved, .leftMouseDragged
]
let mouseMonitor = NSEvent.addGlobalMonitorForEvents(matching: mouseMask) { ev in
    nsMouseEvents += 1
    if ev.type == .leftMouseDown || ev.type == .rightMouseDown {
        nsClickEvents += 1
    }
}
let keyMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { _ in
    nsKeyEvents += 1
}

let posSample = NSEvent.mouseLocation
let posReadable = posSample.x.isFinite && posSample.y.isFinite
let buttonsMask = NSEvent.pressedMouseButtons
let buttonsReadable = buttonsMask == buttonsMask
let cursorReadable = (NSCursor.currentSystem != nil)
let cgBtnState = CGEventSource.buttonState(.combinedSessionState, button: .left)
let cgBtnReadable = (cgBtnState == true || cgBtnState == false)

let passiveSecs = Double(ProcessInfo.processInfo.environment["ADR0008_LISTEN_SECS"] ?? "2.0") ?? 2.0
let runUntil = Date().addingTimeInterval(passiveSecs)
while Date() < runUntil {
    RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.05))
}

if let m = mouseMonitor { NSEvent.removeMonitor(m) }
if let k = keyMonitor { NSEvent.removeMonitor(k) }
if let src = cgTapSource { CFRunLoopRemoveSource(CFRunLoopGetCurrent(), src, .commonModes) }

let perm = PermissionProbe(
    ax_is_process_trusted: axTrusted,
    cg_preflight_listen_event_access: listenAccess,
    cg_preflight_post_event_access: postAccess,
    cg_event_tap_mouse_created: cgMouseTap != nil,
    cg_event_tap_key_created: cgKeyTap != nil,
    cg_event_tap_events_received: cgTapEvents,
    nsevent_global_mouse_monitor_registered: mouseMonitor != nil,
    nsevent_global_key_monitor_registered: keyMonitor != nil,
    nsevent_mouse_location_readable: posReadable,
    nsevent_pressed_mouse_buttons_readable: buttonsReadable,
    nscursor_current_system_readable: cursorReadable,
    cg_button_state_readable: cgBtnReadable,
    nsevent_mouse_events_received: nsMouseEvents,
    nsevent_key_events_received: nsKeyEvents,
    nsevent_click_events_received: nsClickEvents,
    passive_listen_secs: passiveSecs
)

let clockSync = checkClockSync()
let benchSecs = Double(ProcessInfo.processInfo.environment["ADR0008_BENCH_SECS"] ?? "3.0") ?? 3.0

var benchmarks: [PollRateResult] = []
// 1. Pure position + buttons (no cursor image) at 60/120/240 Hz
for hz in [60, 120, 240] {
    benchmarks.append(runPollBenchmark(variant: "pos_buttons_only", targetHz: hz, durationSecs: benchSecs, timerMode: "dispatch_source_timer"))
}
// 2. Position + buttons + NSCursor.currentSystem metadata (hotSpot/size, no TIFF)
for hz in [60, 120] {
    benchmarks.append(runPollBenchmark(variant: "pos_buttons_cursor_meta", targetHz: hz, durationSecs: benchSecs, timerMode: "dispatch_source_timer"))
}
// 3. Position + buttons + NSCursor.currentSystem decimated to 10Hz
benchmarks.append(runPollBenchmark(variant: "pos_buttons_cursor_10hz", targetHz: 60, durationSecs: benchSecs, timerMode: "dispatch_source_timer"))
benchmarks.append(runPollBenchmark(variant: "pos_buttons_cursor_10hz", targetHz: 120, durationSecs: benchSecs, timerMode: "dispatch_source_timer"))
// 4. Anti-pattern baseline: TIFF serialization every tick at 60Hz
benchmarks.append(runPollBenchmark(variant: "pos_buttons_cursor_tiff", targetHz: 60, durationSecs: benchSecs, timerMode: "dispatch_source_timer"))
// 5. Deadline-compensated nanosleep comparison at 60Hz (pos_buttons_only)
benchmarks.append(runPollBenchmark(variant: "pos_buttons_only", targetHz: 60, durationSecs: benchSecs, timerMode: "nanosleep_compensated"))

let report = Adr0008Report(
    hardware: shellOut("/usr/sbin/sysctl", ["-n", "machdep.cpu.brand_string"]),
    macos_version: shellOut("/usr/bin/sw_vers", ["-productVersion"]),
    permission_probe: perm,
    clock_sync: clockSync,
    poll_benchmarks: benchmarks
)

let outPath = ProcessInfo.processInfo.environment["ADR0008_OUT"]
    ?? "/Users/kabuto/Desktop/huanyu-hibiki/coding/repos/huanyu-lumen/.scratch/adr0008/report.json"
let outURL = URL(fileURLWithPath: outPath)
try FileManager.default.createDirectory(at: outURL.deletingLastPathComponent(), withIntermediateDirectories: true)
let enc = JSONEncoder()
enc.outputFormatting = [.prettyPrinted, .sortedKeys]
let data = try enc.encode(report)
try data.write(to: outURL)
print("ADR0008_REPORT_WRITTEN=\(outPath)")
print(String(data: data, encoding: .utf8) ?? "")
