import AppKit
import ApplicationServices
import CoreGraphics
import Darwin
import Foundation

struct ProbeSample: Codable {
    let x: Double
    let y: Double
    let ax_error: Int32
    let hit_pid: Int32
    let pid_matches: Bool
    let role: String
    let subrole: String
    let name: String
    let name_redacted: Bool
    let is_password: Bool
    let depth: Int
    let named: Bool
    let sane_bounds: Bool
    let clipped_sane_bounds: Bool
    let sane_fail_reason: String
    let rect: [Double]?
    let latency_us: Double
}

struct WindowSummary: Codable {
    let app_name: String
    let bundle_id: String
    let pid: Int32
    let window_title: String
    let window_bounds: [Double]
    let manual_ax_applied: Bool
    let manual_ax_set_latency_us: Double?
    let manual_ax_set_error: Int32?
    let samples: Int
    let ok_count: Int
    let err_count: Int
    let pid_match_count: Int
    let pid_match_pct: Double
    let named_count: Int
    let sane_count: Int
    let clipped_sane_count: Int
    let named_pct: Double
    let sane_pct: Double
    let clipped_sane_pct: Double
    let p50_us: Double
    let p95_us: Double
    let max_us: Double
    let rss_before_kb: Double
    let rss_after_kb: Double
    let rss_delta_kb: Double
    let top_errors: [String: Int]
    let depth_histogram: [String: Int]
    let unnamed_roles: [String: Int]
    let sane_fail_reasons: [String: Int]
}

struct E2Report: Codable {
    let hardware: String
    let macos_version: String
    let screen_logical_size: [Double]
    let ax_is_process_trusted: Bool
    let probe_error_when_untrusted: Int32?
    let total_points: Int
    let aggregate_pid_match_pct: Double
    let aggregate_named_pct: Double
    let aggregate_sane_pct: Double
    let aggregate_p50_us: Double
    let aggregate_p95_us: Double
    let windows: [WindowSummary]
}

var tb = mach_timebase_info_data_t()

@inline(__always)
func nowUs() -> Double {
    let ticks = mach_continuous_time()
    let ns = (UInt128(ticks) * UInt128(tb.numer)) / UInt128(tb.denom)
    return Double(ns) / 1000.0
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

func processRssKb(pid: Int32) -> Double {
    let out = shellOut("/bin/ps", ["-o", "rss=", "-p", "\(pid)"])
    return Double(out) ?? 0.0
}

func axStringAttr(_ el: AXUIElement, _ attr: String) -> String? {
    var val: CFTypeRef?
    let err = AXUIElementCopyAttributeValue(el, attr as CFString, &val)
    guard err == .success, let v = val else { return nil }
    if let s = v as? String {
        let t = s.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? nil : t
    }
    return nil
}

func axTitleUiElementText(_ el: AXUIElement) -> String? {
    var val: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, kAXTitleUIElementAttribute as CFString, &val) == .success,
          let v = val,
          CFGetTypeID(v) == AXUIElementGetTypeID() else {
        return nil
    }
    let titleEl = v as! AXUIElement
    return axStringAttr(titleEl, kAXTitleAttribute) ?? axStringAttr(titleEl, kAXValueAttribute)
}

func axRectAttr(_ el: AXUIElement) -> CGRect? {
    var posVal: CFTypeRef?
    var sizeVal: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, kAXPositionAttribute as CFString, &posVal) == .success,
          AXUIElementCopyAttributeValue(el, kAXSizeAttribute as CFString, &sizeVal) == .success,
          let pv = posVal, let sv = sizeVal else {
        return nil
    }
    var pt = CGPoint.zero
    var sz = CGSize.zero
    guard CFGetTypeID(pv) == AXValueGetTypeID(),
          CFGetTypeID(sv) == AXValueGetTypeID(),
          AXValueGetValue(pv as! AXValue, .cgPoint, &pt),
          AXValueGetValue(sv as! AXValue, .cgSize, &sz) else {
        return nil
    }
    return CGRect(origin: pt, size: sz)
}

func axParent(_ el: AXUIElement) -> AXUIElement? {
    var val: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, kAXParentAttribute as CFString, &val) == .success,
          let v = val,
          CFGetTypeID(v) == AXUIElementGetTypeID() else {
        return nil
    }
    return (v as! AXUIElement)
}

func extractElementName(_ el: AXUIElement, role: String, isPassword: Bool) -> (name: String, named: Bool, redacted: Bool) {
    if isPassword {
        let hasLabel = (axStringAttr(el, kAXTitleAttribute) != nil)
            || (axStringAttr(el, kAXDescriptionAttribute) != nil)
            || (axStringAttr(el, kAXHelpAttribute) != nil)
            || (axTitleUiElementText(el) != nil)
        return ("", hasLabel, true)
    }
    let candidates = [
        axStringAttr(el, kAXTitleAttribute),
        axStringAttr(el, kAXDescriptionAttribute),
        axTitleUiElementText(el),
        axStringAttr(el, kAXHelpAttribute),
        axStringAttr(el, kAXPlaceholderValueAttribute),
        (role == "AXStaticText" || role == "AXButton" || role == "AXMenuItem"
            || role == "AXLink" || role == "AXTextField" || role == "AXTextArea"
            || role == "AXCell" || role == "AXRow")
            ? axStringAttr(el, kAXValueAttribute)
            : nil
    ]
    for cand in candidates {
        if let s = cand, !s.isEmpty, s != role {
            return (String(s.prefix(120)), true, false)
        }
    }
    return ("", false, false)
}

func probePoint(
    systemWide: AXUIElement,
    expectedPid: Int32,
    winBounds: CGRect,
    x: Double,
    y: Double,
    screenArea: Double
) -> ProbeSample {
    let t0 = nowUs()
    var hit: AXUIElement?
    let err = AXUIElementCopyElementAtPosition(systemWide, Float(x), Float(y), &hit)
    guard err == .success, let el0 = hit else {
        let dt = nowUs() - t0
        return ProbeSample(
            x: x, y: y, ax_error: err.rawValue,
            hit_pid: 0, pid_matches: false,
            role: "", subrole: "", name: "", name_redacted: false,
            is_password: false, depth: 0, named: false, sane_bounds: false,
            clipped_sane_bounds: false,
            sane_fail_reason: "ax_error", rect: nil, latency_us: dt
        )
    }

    var hitPid: pid_t = 0
    AXUIElementGetPid(el0, &hitPid)
    let pidMatches = (hitPid == expectedPid)

    var current = el0
    var chosenRole = axStringAttr(current, kAXRoleAttribute) ?? ""
    var chosenSubrole = axStringAttr(current, kAXSubroleAttribute) ?? ""
    var isPassword = (chosenSubrole == "AXSecureTextField" || chosenRole == "AXSecureTextField")
    var (name, named, redacted) = extractElementName(current, role: chosenRole, isPassword: isPassword)
    var chosenRect = axRectAttr(current)
    var depth = 0

    if !named && !isPassword {
        for hop in 1...2 {
            guard let parent = axParent(current) else { break }
            let pRole = axStringAttr(parent, kAXRoleAttribute) ?? ""
            let pSub = axStringAttr(parent, kAXSubroleAttribute) ?? ""
            let pPwd = (pSub == "AXSecureTextField" || pRole == "AXSecureTextField")
            let pRes = extractElementName(parent, role: pRole, isPassword: pPwd)
            if pRes.named || pPwd {
                chosenRole = pRole
                chosenSubrole = pSub
                isPassword = pPwd
                name = pRes.name
                named = pRes.named
                redacted = pRes.redacted
                if let r = axRectAttr(parent) {
                    chosenRect = r
                }
                depth = hop
                break
            }
            current = parent
        }
    }

    let dt = nowUs() - t0
    var sane = false
    var clippedSane = false
    var failReason = "ok"
    var rectArr: [Double]? = nil
    if let r = chosenRect {
        rectArr = [Double(r.origin.x), Double(r.origin.y), Double(r.size.width), Double(r.size.height)]
        let area = Double(r.size.width * r.size.height)
        let contains = x >= Double(r.minX) && x <= Double(r.maxX) && y >= Double(r.minY) && y <= Double(r.maxY)
        if !contains {
            failReason = "point_outside"
        } else if area < 400.0 {
            failReason = "too_small"
        } else if area > (screenArea / 2.0) {
            failReason = "too_large"
        } else {
            sane = true
        }
        let cr = r.intersection(winBounds)
        if !cr.isNull {
            let cArea = Double(cr.size.width * cr.size.height)
            let cContains = x >= Double(cr.minX) && x <= Double(cr.maxX) && y >= Double(cr.minY) && y <= Double(cr.maxY)
            clippedSane = cContains && cArea >= 400.0 && cArea <= (screenArea / 2.0)
        }
    } else {
        failReason = "rect_nil"
    }

    return ProbeSample(
        x: x, y: y, ax_error: 0,
        hit_pid: hitPid, pid_matches: pidMatches,
        role: chosenRole, subrole: chosenSubrole, name: name,
        name_redacted: redacted, is_password: isPassword,
        depth: depth, named: named, sane_bounds: sane,
        clipped_sane_bounds: clippedSane,
        sane_fail_reason: failReason, rect: rectArr, latency_us: dt
    )
}

func samplePoints(in bounds: CGRect, count: Int = 120) -> [(Double, Double)] {
    let cols = 12
    let rows = 10
    var state: UInt64 = 0x5EED_E200_1234_5678
    func nextRand() -> Double {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return Double((state >> 33) & 0x7FFF_FFFF) / Double(0x7FFF_FFFF)
    }
    var pts: [(Double, Double)] = []
    pts.reserveCapacity(count)
    let margin = 4.0
    let w = max(1.0, Double(bounds.width) - margin * 2)
    let h = max(1.0, Double(bounds.height) - margin * 2)
    for r in 0..<rows {
        for c in 0..<cols {
            let fx = (Double(c) + 0.15 + 0.70 * nextRand()) / Double(cols)
            let fy = (Double(r) + 0.15 + 0.70 * nextRand()) / Double(rows)
            pts.append((Double(bounds.origin.x) + margin + fx * w,
                        Double(bounds.origin.y) + margin + fy * h))
        }
    }
    return pts
}

struct TargetWindow {
    let appName: String
    let bundleId: String
    let pid: Int32
    let title: String
    let bounds: CGRect
}

func discoverTargetWindows() -> [TargetWindow] {
    guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
        return []
    }
    let selfPid = getpid()
    var bestByPid: [Int32: TargetWindow] = [:]
    var order: [Int32] = []
    for info in list {
        guard let layer = info[kCGWindowLayer as String] as? Int, layer == 0,
              let pid = info[kCGWindowOwnerPID as String] as? Int32, pid != selfPid,
              let owner = info[kCGWindowOwnerName as String] as? String,
              let bDict = info[kCGWindowBounds as String] as? [String: Any],
              let rect = CGRect(dictionaryRepresentation: bDict as CFDictionary) else {
            continue
        }
        if rect.width < 250 || rect.height < 200 { continue }
        if owner == "Window Server" || owner == "Dock" || owner == "Control Center" || owner == "Notification Center" {
            continue
        }
        let title = (info[kCGWindowName as String] as? String) ?? ""
        let bundleId = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier ?? ""
        let candidate = TargetWindow(appName: owner, bundleId: bundleId, pid: pid, title: title, bounds: rect)
        if let prev = bestByPid[pid] {
            if rect.width * rect.height > prev.bounds.width * prev.bounds.height {
                bestByPid[pid] = candidate
            }
        } else {
            bestByPid[pid] = candidate
            order.append(pid)
        }
    }
    return order.compactMap { bestByPid[$0] }
}

func bringToFront(pid: Int32) {
    let appEl = AXUIElementCreateApplication(pid)
    AXUIElementSetAttributeValue(appEl, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    if let running = NSRunningApplication(processIdentifier: pid) {
        running.activate()
    }
    // Also raise the app's main window via AXRaise if available.
    var winVal: CFTypeRef?
    if AXUIElementCopyAttributeValue(appEl, kAXFocusedWindowAttribute as CFString, &winVal) == .success,
       let wv = winVal, CFGetTypeID(wv) == AXUIElementGetTypeID() {
        AXUIElementPerformAction(wv as! AXUIElement, kAXRaiseAction as CFString)
    }
    usleep(350_000)
}

func runWindowPass(
    systemWide: AXUIElement,
    win: TargetWindow,
    screenArea: Double,
    manualAttr: String?
) -> (WindowSummary, [ProbeSample]) {
    let rssBefore = processRssKb(pid: win.pid)

    var manualLatencyUs: Double? = nil
    var manualErr: Int32? = nil
    if let attr = manualAttr {
        let appEl = AXUIElementCreateApplication(win.pid)
        let t0 = nowUs()
        let e = AXUIElementSetAttributeValue(appEl, attr as CFString, kCFBooleanTrue)
        manualLatencyUs = nowUs() - t0
        manualErr = e.rawValue
        usleep(300_000)
    }

    bringToFront(pid: win.pid)

    let pts = samplePoints(in: win.bounds, count: 120)
    var samples: [ProbeSample] = []
    samples.reserveCapacity(pts.count)
    var errHist: [String: Int] = [:]
    var depthHist: [String: Int] = [:]
    var unnamedRoles: [String: Int] = [:]
    var saneFail: [String: Int] = [:]
    for (x, y) in pts {
        let s = probePoint(systemWide: systemWide, expectedPid: win.pid, winBounds: win.bounds, x: x, y: y, screenArea: screenArea)
        samples.append(s)
        if s.ax_error != 0 {
            errHist["\(s.ax_error)", default: 0] += 1
        }
        depthHist["\(s.depth)", default: 0] += 1
        if !s.named {
            let key = s.role.isEmpty ? "<empty>" : s.role
            unnamedRoles[key, default: 0] += 1
        }
        if !s.sane_bounds {
            saneFail[s.sane_fail_reason, default: 0] += 1
        }
    }

    let rssAfter = processRssKb(pid: win.pid)
    // Clean up AXEnhancedUserInterface so we do not leave VoiceOver mode enabled on user's apps.
    if manualAttr == "AXEnhancedUserInterface" {
        let appEl = AXUIElementCreateApplication(win.pid)
        AXUIElementSetAttributeValue(appEl, "AXEnhancedUserInterface" as CFString, kCFBooleanFalse)
    }

    let okCount = samples.filter { $0.ax_error == 0 }.count
    let errCount = samples.count - okCount
    let pidMatchCount = samples.filter { $0.pid_matches }.count
    let namedCount = samples.filter { $0.named }.count
    let saneCount = samples.filter { $0.sane_bounds }.count
    let clippedSaneCount = samples.filter { $0.clipped_sane_bounds }.count
    let lats = samples.map { $0.latency_us }.sorted()

    let summary = WindowSummary(
        app_name: manualAttr == "AXEnhancedUserInterface" ? "\(win.appName) [EnhancedUI]" : win.appName,
        bundle_id: win.bundleId,
        pid: win.pid,
        window_title: win.title,
        window_bounds: [Double(win.bounds.origin.x), Double(win.bounds.origin.y), Double(win.bounds.width), Double(win.bounds.height)],
        manual_ax_applied: manualAttr != nil,
        manual_ax_set_latency_us: manualLatencyUs,
        manual_ax_set_error: manualErr,
        samples: samples.count,
        ok_count: okCount,
        err_count: errCount,
        pid_match_count: pidMatchCount,
        pid_match_pct: Double(pidMatchCount) * 100.0 / Double(max(1, samples.count)),
        named_count: namedCount,
        sane_count: saneCount,
        clipped_sane_count: clippedSaneCount,
        named_pct: Double(namedCount) * 100.0 / Double(max(1, samples.count)),
        sane_pct: Double(saneCount) * 100.0 / Double(max(1, samples.count)),
        clipped_sane_pct: Double(clippedSaneCount) * 100.0 / Double(max(1, samples.count)),
        p50_us: percentile(lats, 0.50),
        p95_us: percentile(lats, 0.95),
        max_us: lats.last ?? 0,
        rss_before_kb: rssBefore,
        rss_after_kb: rssAfter,
        rss_delta_kb: rssAfter - rssBefore,
        top_errors: errHist,
        depth_histogram: depthHist,
        unnamed_roles: unnamedRoles,
        sane_fail_reasons: saneFail
    )
    return (summary, samples)
}

mach_timebase_info(&tb)
let screenSize = NSScreen.main?.frame.size ?? CGSize(width: 1470, height: 956)
let screenArea = Double(screenSize.width * screenSize.height)
let systemWide = AXUIElementCreateSystemWide()
let trusted = AXIsProcessTrusted()

let outPath = ProcessInfo.processInfo.environment["E2_OUT"]
    ?? "/Users/kabuto/Desktop/huanyu-hibiki/coding/repos/huanyu-lumen/.scratch/e2-ax/report.json"

var untrustedErr: Int32? = nil
var summaries: [WindowSummary] = []
var allLats: [Double] = []
var totalPidMatch = 0
var totalNamed = 0
var totalSane = 0
var totalPts = 0

if !trusted {
    var el: AXUIElement?
    let e = AXUIElementCopyElementAtPosition(systemWide, Float(screenSize.width / 2), Float(screenSize.height / 2), &el)
    untrustedErr = e.rawValue
} else {
    let windows = discoverTargetWindows()
    let electronHints = ["Electron", "Orca", "ego", "Code", "Chrome", "Edge", "Cursor", "QQ", "quark", "Safari"]
    for win in windows {
        let (sum, samples) = runWindowPass(systemWide: systemWide, win: win, screenArea: screenArea, manualAttr: nil)
        summaries.append(sum)
        allLats.append(contentsOf: samples.map { $0.latency_us })
        totalPidMatch += sum.pid_match_count
        totalNamed += sum.named_count
        totalSane += sum.sane_count
        totalPts += sum.samples

        if electronHints.contains(where: { win.appName.localizedCaseInsensitiveContains($0) || win.bundleId.localizedCaseInsensitiveContains($0) }) {
            let (sumM, _) = runWindowPass(systemWide: systemWide, win: win, screenArea: screenArea, manualAttr: "AXManualAccessibility")
            summaries.append(sumM)
            let (sumE, _) = runWindowPass(systemWide: systemWide, win: win, screenArea: screenArea, manualAttr: "AXEnhancedUserInterface")
            summaries.append(sumE)
        }
    }
}

allLats.sort()
let report = E2Report(
    hardware: shellOut("/usr/sbin/sysctl", ["-n", "machdep.cpu.brand_string"]),
    macos_version: shellOut("/usr/bin/sw_vers", ["-productVersion"]),
    screen_logical_size: [Double(screenSize.width), Double(screenSize.height)],
    ax_is_process_trusted: trusted,
    probe_error_when_untrusted: untrustedErr,
    total_points: totalPts,
    aggregate_pid_match_pct: totalPts > 0 ? Double(totalPidMatch) * 100.0 / Double(totalPts) : 0,
    aggregate_named_pct: totalPts > 0 ? Double(totalNamed) * 100.0 / Double(totalPts) : 0,
    aggregate_sane_pct: totalPts > 0 ? Double(totalSane) * 100.0 / Double(totalPts) : 0,
    aggregate_p50_us: percentile(allLats, 0.50),
    aggregate_p95_us: percentile(allLats, 0.95),
    windows: summaries
)

let outURL = URL(fileURLWithPath: outPath)
try FileManager.default.createDirectory(at: outURL.deletingLastPathComponent(), withIntermediateDirectories: true)
let enc = JSONEncoder()
enc.outputFormatting = [.prettyPrinted, .sortedKeys]
let data = try enc.encode(report)
try data.write(to: outURL)
print("E2_REPORT_WRITTEN=\(outPath)")
print(String(data: data, encoding: .utf8) ?? "")
if !trusted {
    exit(2)
}
