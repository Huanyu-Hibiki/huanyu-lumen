//! `UiaPointProbe` (M3-1 slice 2, E1 回填结论已落地)：one UI Automation point
//! query with a cached property request, the ≤2-hop parent walk for unnamed
//! hits, plus the product wrapper that adds throttling (≥100ms), per-process
//! disable, password redaction and the `semantic.jsonl` emission.
//!
//! E1 engineering notes baked in (docs/research/2026-12-21-e1-e2-semantic-
//! probe-prototype.md):
//! - `get_CachedBoundingRectangle` is broken on windows-rs 0.62 (E_INVALIDARG on
//!   every provider); the rectangle must come from the generic
//!   `GetCachedPropertyValue(30007)` + SAFEARRAY decode — still one single
//!   cross-process call.
//! - COM is initialized STA once per thread (`OnceLock`); the recorder owns a
//!   dedicated probe thread, so `UiaProbe` is `Send`-safe and must be used
//!   from that thread only.
//! - Transparent overlay clicks return "no element" — surfaced as `NoElement`,
//!   which the planner treats like L3 suppression (never scale).
use std::time::{Duration, Instant};

use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Ole::SafeArrayGetElement;
use windows::Win32::System::Variant::{VARIANT, VT_ARRAY, VT_R8, VariantClear};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, UIA_PROPERTY_ID,
};

use crate::CaptureError;
use crate::classify::{self, RectPx};

/// UIA property IDs for the shared cache request (the windows crate does not
/// export these; same values the E1 prototype used).
const UIA_NAME_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30005);
const UIA_CONTROLTYPE_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30003);
const UIA_CLASSNAME_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30012);
const UIA_AUTOMATIONID_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30011);
const UIA_FRAMEWORKID_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30014);
const UIA_ISPASSWORD_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30019);
const UIA_PROCESSID_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30002);
const UIA_BOUNDINGRECTANGLE_PROPERTY_ID: UIA_PROPERTY_ID = UIA_PROPERTY_ID(30007);

/// Minimum spacing between two real UIA probes (architecture §8: 节流 >= 100ms).
pub const PROBE_THROTTLE: Duration = Duration::from_millis(100);

/// One raw element read from the cache. `name_redacted` never carries the
/// secret: password elements get `is_password = true` and no name at all.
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

/// The raw UIA element reader (E1 mechanics).
pub struct UiaProbe {
    automation: IUIAutomation,
    cache_request: IUIAutomationCacheRequest,
}

impl UiaProbe {
    /// Initialises COM (STA) and `IUIAutomation` **on the calling thread**.
    ///
    /// COM apartments are per-thread: the recorder must create the probe on
    /// its dedicated probe thread and keep using it there (E1 prototype's
    /// process-wide `OnceLock` hid this — its selftest only ever probed from
    /// one thread). `CoInitializeEx` is idempotent (S_FALSE = already set up),
    /// so multiple probes on one thread are fine.
    pub fn new() -> Result<Self, CaptureError> {
        // SAFETY: COM apartment initialization for this thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if !(hr.is_ok() || hr == windows::Win32::Foundation::S_FALSE) {
            return Err(CaptureError::Os(format!("CoInitializeEx failed: {hr}")));
        }
        // UIA's client creation has a process-global init race: two threads
        // creating clients simultaneously can see E_FAIL from
        // CreateCacheRequest. Serialize just the client setup (per-thread
        // CoInitializeEx stays outside the lock).
        static UIA_INIT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = UIA_INIT_LOCK.lock().expect("UIA init lock");
        // SAFETY: CoCreateInstance of the in-process UIA client.
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                    CaptureError::Os(format!("CoCreateInstance(CUIAutomation8): {e}"))
                })?;
            let cache_request = automation
                .CreateCacheRequest()
                .map_err(|e| CaptureError::Os(format!("CreateCacheRequest: {e}")))?;
            for property in [
                UIA_NAME_PROPERTY_ID,
                UIA_CONTROLTYPE_PROPERTY_ID,
                UIA_CLASSNAME_PROPERTY_ID,
                UIA_AUTOMATIONID_PROPERTY_ID,
                UIA_FRAMEWORKID_PROPERTY_ID,
                UIA_ISPASSWORD_PROPERTY_ID,
                UIA_PROCESSID_PROPERTY_ID,
                UIA_BOUNDINGRECTANGLE_PROPERTY_ID,
            ] {
                cache_request
                    .AddProperty(property)
                    .map_err(|e| CaptureError::Os(format!("cache AddProperty: {e}")))?;
            }
            Ok(UiaProbe {
                automation,
                cache_request,
            })
        }
    }

    /// One point query: `ElementFromPointBuildCache` + cached reads + the ≤2-hop
    /// parent walk for unnamed hits (E1 decision T2/T3 mechanics). The query
    /// time lands in `ElementInfo::query_us` (E1 budget: p95 < 20ms).
    pub fn probe_point(&self, x: i32, y: i32) -> Result<ElementInfo, CaptureError> {
        let t0 = Instant::now();
        // SAFETY: plain COM calls on our own apartment.
        unsafe {
            let element: IUIAutomationElement = self
                .automation
                .ElementFromPointBuildCache(POINT { x, y }, &self.cache_request)
                .map_err(|e| CaptureError::Os(format!("ElementFromPointBuildCache: {e}")))?;
            let mut info = Self::cached_element_info(&element, 0)?;
            if !classify::is_named(&info.name, &info.class_name) {
                let walker = self
                    .automation
                    .ControlViewWalker()
                    .map_err(|e| CaptureError::Os(format!("ControlViewWalker: {e}")))?;
                let mut current = element.clone();
                for hop in 1..=2_u8 {
                    let Ok(parent) = walker.GetParentElement(&current) else {
                        break;
                    };
                    current = parent;
                    // The walker hands out uncached elements: re-read the
                    // parent properties through a fresh cache fetch.
                    let Ok(cached) = current.BuildUpdatedCache(&self.cache_request) else {
                        continue;
                    };
                    if let Ok(parent_info) = Self::cached_element_info(&cached, hop) {
                        if classify::is_named(&parent_info.name, &parent_info.class_name) {
                            info = parent_info;
                            break;
                        }
                    }
                }
            }
            info.query_us = u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX);
            Ok(info)
        }
    }

    /// The direct parent's rectangle (physical px), for the small-control lift.
    pub fn parent_rect(&self, x: i32, y: i32) -> Result<Option<RectPx>, CaptureError> {
        // SAFETY: plain COM calls on our own apartment.
        unsafe {
            let element: IUIAutomationElement = self
                .automation
                .ElementFromPointBuildCache(POINT { x, y }, &self.cache_request)
                .map_err(|e| CaptureError::Os(format!("ElementFromPointBuildCache: {e}")))?;
            let walker = self
                .automation
                .ControlViewWalker()
                .map_err(|e| CaptureError::Os(format!("ControlViewWalker: {e}")))?;
            let parent = match walker.GetParentElement(&element) {
                Ok(parent) => parent,
                Err(_) => return Ok(None),
            };
            let cached = match parent.BuildUpdatedCache(&self.cache_request) {
                Ok(cached) => cached,
                Err(_) => return Ok(None),
            };
            Ok(Self::cached_rect(&cached))
        }
    }

    fn cached_element_info(
        element: &IUIAutomationElement,
        depth: u8,
    ) -> Result<ElementInfo, CaptureError> {
        // SAFETY: plain COM property reads on an element we just fetched.
        unsafe {
            let name = element
                .CachedName()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let control_type = element.CachedControlType().map(|id| id.0).unwrap_or(0);
            let localized = element
                .CachedLocalizedControlType()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let class_name = element
                .CachedClassName()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let automation_id = element
                .CachedAutomationId()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let framework_id = element
                .CachedFrameworkId()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let is_password = element
                .CachedIsPassword()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let pid = element.CachedProcessId().unwrap_or(0);
            let rect = Self::cached_rect(element);
            Ok(ElementInfo {
                name: name.trim().to_owned(),
                is_password,
                control_type,
                control_type_name: if localized.is_empty() {
                    classify::control_type_english(control_type).to_owned()
                } else {
                    localized
                },
                class_name,
                automation_id,
                framework_id,
                depth,
                pid: pid as u32,
                rect,
                query_us: 0,
            })
        }
    }

    /// Bounding rectangle from the cache request via the generic property
    /// getter (E1: the convenience getter is broken on windows-rs 0.62).
    fn cached_rect(element: &IUIAutomationElement) -> Option<RectPx> {
        // SAFETY: VARIANT lifecycle is handled right after the decode.
        unsafe {
            let mut value = element
                .GetCachedPropertyValue(UIA_BOUNDINGRECTANGLE_PROPERTY_ID)
                .ok()?;
            let decoded = Self::decode_rect_variant(&value);
            let _ = VariantClear(&mut value);
            decoded.or_else(|| {
                element.CurrentBoundingRectangle().ok().map(|r| RectPx {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                })
            })
        }
    }

    /// UIA ships `BoundingRectangle` as a SAFEARRAY of 4 doubles
    /// `[left, top, width, height]` (VT_ARRAY|VT_R8, physical screen px).
    fn decode_rect_variant(value: &VARIANT) -> Option<RectPx> {
        // SAFETY: reading the SAFEARRAY inside the VARIANT, released by the caller.
        unsafe {
            let header = &value.Anonymous.Anonymous;
            if header.vt != VT_ARRAY | VT_R8 {
                return None;
            }
            let array = header.Anonymous.parray;
            if array.is_null() {
                return None;
            }
            let mut values = [0.0_f64; 4];
            for (index, slot) in values.iter_mut().enumerate() {
                SafeArrayGetElement(array, &(index as i32), slot as *mut f64 as *mut _).ok()?;
            }
            let [left, top, width, height] = values;
            if width < 0.0 || height < 0.0 {
                return None;
            }
            Some(RectPx {
                left: left as i32,
                top: top as i32,
                right: (left + width) as i32,
                bottom: (top + height) as i32,
            })
        }
    }
}
