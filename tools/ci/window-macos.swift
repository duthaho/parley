import CoreGraphics
import Foundation

let pid = Int(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
for window in windows {
    if window[kCGWindowOwnerPID as String] as? Int == pid,
       window[kCGWindowLayer as String] as? Int == 0,
       let id = window[kCGWindowNumber as String] as? Int,
       let bounds = window[kCGWindowBounds as String] as? [String: Any],
       (bounds["Width"] as? Int ?? 0) > 0,
       (bounds["Height"] as? Int ?? 0) > 0 {
        let evidence: [String: Any] = ["id": id, "pid": pid, "bounds": bounds,
            "owner": window[kCGWindowOwnerName as String] as? String ?? ""]
        let data = try JSONSerialization.data(withJSONObject: evidence, options: [.sortedKeys])
        print(String(data: data, encoding: .utf8)!)
        break
    }
}
