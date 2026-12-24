//! Pure classification rules for the semantic probe (ported from the E1
//! prototype, `experiments/uia-probe/src/classify.rs`): what counts as a
//! "named" element, what counts as "sane" bounds, and the static control-type
//! names used when a provider gives no localized name. Pure: fully offline
//! testable, shared by every future platform probe.

/// Minimum spacing between two real semantic probes (architecture §8: 节流 >= 100ms).
pub const PROBE_THROTTLE: std::time::Duration = std::time::Duration::from_millis(100);

/// One raw element read from the platform accessibility provider.
/// Password elements set `is_password = true` and carry no name at all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ElementInfo {
    pub name: String,
    pub is_password: bool,
    pub control_type: i32,
    pub control_type_name: String,
    pub class_name: String,
    pub automation_id: String,
    pub framework_id: String,
    /// Parent hops taken to reach this info (0 = the hit itself).
    pub depth: u8,
    pub pid: u32,
    pub rect: Option<RectPx>,
    pub query_us: u64,
}

/// Physical-pixel rectangle (Win32 RECT convention: right/bottom exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectPx {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn area_px2(&self) -> i64 {
        i64::from(self.width()) * i64::from(self.height())
    }

    /// Edges inclusive.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Largest sane element: half the capture screen. Anything bigger is a
/// document/pane hit rather than the control the user aimed at (E1).
pub const MIN_SANE_AREA_PX2: i64 = 400;

/// Smallest sane element: a 20×20 px control (E1).
pub const MAX_SANE_AREA_DIVISOR: i64 = 2;

/// A hit counts as "named" when the provider returned a non-blank name that is
/// not just the class name echoed back (Win32 proxies do that for unlabeled
/// controls). Class names are case-insensitive in Win32, so is the comparison.
pub fn is_named(name: &str, class_name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && !name.eq_ignore_ascii_case(class_name.trim())
}

/// The click point must be inside the rectangle (edges inclusive) and the area
/// must be within `[400 px², capture_screen / 2]`.
pub fn sane_bounds(rect: &RectPx, x: i32, y: i32, capture_area_px2: i64) -> bool {
    let area = rect.area_px2();
    rect.contains(x, y)
        && area >= MIN_SANE_AREA_PX2
        && area <= capture_area_px2 / MAX_SANE_AREA_DIVISOR
}

/// English names for `UIA_ControlTypeId` values (50000..50040). Used as a
/// stable grouping key; the provider's localized name is kept separately.
pub fn control_type_english(id: i32) -> &'static str {
    match id {
        50000 => "Button",
        50001 => "Calendar",
        50002 => "CheckBox",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50006 => "Image",
        50007 => "ListItem",
        50008 => "List",
        50009 => "Menu",
        50010 => "MenuBar",
        50011 => "MenuItem",
        50012 => "ProgressBar",
        50013 => "RadioButton",
        50014 => "ScrollBar",
        50015 => "Slider",
        50016 => "Spinner",
        50017 => "StatusBar",
        50018 => "Tab",
        50019 => "TabItem",
        50020 => "Text",
        50021 => "ToolBar",
        50022 => "ToolTip",
        50023 => "Tree",
        50024 => "TreeItem",
        50025 => "Custom",
        50026 => "Group",
        50027 => "Thumb",
        50028 => "DataGrid",
        50029 => "DataItem",
        50030 => "Document",
        50031 => "SplitButton",
        50032 => "Window",
        50033 => "Pane",
        50034 => "Header",
        50035 => "HeaderItem",
        50036 => "Table",
        50037 => "TitleBar",
        50038 => "Separator",
        50039 => "SemanticZoom",
        50040 => "AppBar",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN_AREA: i64 = 1920 * 1080;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> RectPx {
        RectPx {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    #[test]
    fn named_requires_non_blank_name_not_equal_to_class() {
        assert!(is_named("Submit", "Button"));
        assert!(is_named("Submit", ""));
        assert!(!is_named("", "Button"));
        assert!(!is_named("   ", "Button"));
        assert!(!is_named("Edit", "Edit"));
        assert!(
            !is_named("edit", "Edit"),
            "Win32 class names are case-insensitive"
        );
        assert!(!is_named(" Edit ", "Edit"));
    }

    #[test]
    fn sane_bounds_requires_containment() {
        let r = rect(100, 100, 200, 140); // 100x40 = 4000 px²
        assert!(sane_bounds(&r, 150, 120, SCREEN_AREA));
        assert!(
            sane_bounds(&r, 100, 100, SCREEN_AREA),
            "edges are inclusive"
        );
        assert!(sane_bounds(&r, 199, 139, SCREEN_AREA));
        assert!(
            !sane_bounds(&r, 200, 120, SCREEN_AREA),
            "right/bottom exclusive"
        );
        assert!(!sane_bounds(&r, 150, 99, SCREEN_AREA));
    }

    #[test]
    fn sane_bounds_area_limits() {
        assert!(
            sane_bounds(&rect(0, 0, 20, 20), 5, 5, SCREEN_AREA),
            "exactly 400 px² is sane"
        );
        assert!(
            !sane_bounds(&rect(0, 0, 19, 20), 5, 5, SCREEN_AREA),
            "380 px² is too small"
        );
        let half = SCREEN_AREA / 2;
        assert!(
            sane_bounds(&rect(0, 0, 1920, 540), 5, 5, SCREEN_AREA),
            "exactly 50% is sane"
        );
        assert_eq!(rect(0, 0, 1920, 540).area_px2(), half);
        assert!(
            !sane_bounds(&rect(0, 0, 1920, 541), 5, 5, SCREEN_AREA),
            "over 50% is not sane"
        );
    }

    #[test]
    fn sane_bounds_rejects_degenerate_and_negative_rects() {
        assert!(
            !sane_bounds(&rect(200, 200, 100, 100), 150, 150, SCREEN_AREA),
            "inverted rect"
        );
        assert!(
            !sane_bounds(&rect(10, 10, 10, 10), 10, 10, SCREEN_AREA),
            "zero area"
        );
        // Negative-coordinate monitors still work through plain arithmetic.
        assert!(sane_bounds(
            &rect(-1900, 100, -1800, 150),
            -1850,
            120,
            SCREEN_AREA
        ));
    }

    #[test]
    fn control_type_names() {
        assert_eq!(control_type_english(50000), "Button");
        assert_eq!(control_type_english(50030), "Document");
        assert_eq!(control_type_english(50032), "Window");
        assert_eq!(control_type_english(1), "Unknown");
    }
}
