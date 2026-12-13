//! On-screen application windows and a bounded, read-only AX snapshot.
//! Never request AXValue, selected text or document contents.
use super::{ObservedEnvironment, SemanticObserver};
use aether_state::{Provenance, Rect, SemanticNode, WindowInfo};
use core_foundation::{
    array::CFArray,
    base::{CFType, CFTypeID, CFTypeRef, TCFType},
    boolean::CFBoolean,
    dictionary::CFDictionary,
    number::CFNumber,
    string::{CFString, CFStringRef},
};
use core_graphics::{geometry::CGRect, window};
use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    ptr,
    time::{Duration, Instant},
};

pub(super) struct MacObserver;

impl SemanticObserver for MacObserver {
    fn observe(&self) -> Pin<Box<dyn Future<Output = ObservedEnvironment> + Send + '_>> {
        Box::pin(async {
            // A hung app must not stall the session or accumulate blocking workers.
            static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
            let Ok(permit) = SLOT.try_acquire() else {
                return ObservedEnvironment::degraded();
            };
            let task = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                snapshot()
            });
            tokio::time::timeout(Duration::from_millis(500), task)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_else(ObservedEnvironment::degraded)
        })
    }
}

fn window_info(dict: &CFDictionary<CFString, CFType>) -> Option<WindowInfo> {
    let number = |key: &str| {
        dict.find(&CFString::new(key))?
            .downcast::<CFNumber>()?
            .to_i64()
    };
    let label = |key: &str| {
        dict.find(&CFString::new(key))?
            .downcast::<CFString>()
            .map(|s| short(&s.to_string()))
    };
    if number("kCGWindowLayer")? != 0 {
        return None;
    }
    let id = number("kCGWindowNumber")?;
    let pid = u32::try_from(number("kCGWindowOwnerPID")?).ok()?;
    let bounds = dict
        .find(&CFString::new("kCGWindowBounds"))?
        .downcast::<CFDictionary>()?;
    let rect = CGRect::from_dict_representation(&bounds)?;
    if rect.size.width < 1. || rect.size.height < 1. {
        return None;
    }
    Some(WindowInfo {
        id: format!("mac:{pid}:{id}"),
        app_id: label("kCGWindowOwnerName")?,
        title: label("kCGWindowName").unwrap_or_default(),
        bounds: Rect {
            x: rect.origin.x as i32,
            y: rect.origin.y as i32,
            width: rect.size.width as u32,
            height: rect.size.height as u32,
        },
        focused: false,
        pid: Some(pid),
        display_idx: None,
    })
}

fn short(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(128).collect()
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementGetPid(element: CFTypeRef, pid: *mut i32) -> i32;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, timeout: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        name: CFStringRef,
        out: *mut CFTypeRef,
    ) -> i32;
}

struct Element(CFType);
impl Element {
    fn from(value: CFType) -> Option<Self> {
        // SAFETY: every value is a retained CF object. Only AX elements pass.
        unsafe {
            if value.type_of() != AXUIElementGetTypeID() {
                return None;
            }
            AXUIElementSetMessagingTimeout(value.as_CFTypeRef(), 0.04);
        }
        Some(Self(value))
    }
    fn attr(&self, name: &str) -> Option<CFType> {
        let key = CFString::new(name);
        let mut out = ptr::null();
        // SAFETY: both inputs remain alive during the call. Successful Copy
        // results carry one retain, transferred to the returned CFType.
        unsafe {
            if AXUIElementCopyAttributeValue(
                self.0.as_CFTypeRef(),
                key.as_concrete_TypeRef(),
                &mut out,
            ) != 0
                || out.is_null()
            {
                return None;
            }
            Some(CFType::wrap_under_create_rule(out))
        }
    }
    fn label(&self, name: &str) -> Option<String> {
        self.attr(name)?
            .downcast::<CFString>()
            .map(|s| short(&s.to_string()))
            .filter(|s| !s.is_empty())
    }
    fn flag(&self, name: &str) -> bool {
        self.attr(name)
            .and_then(|v| v.downcast::<CFBoolean>())
            .is_some_and(bool::from)
    }
}

fn focused_window() -> Option<(u32, Element)> {
    let mut pid = 0;
    // SAFETY: Create returns an owned AX element. GetPid writes a single pid_t.
    unsafe {
        let raw = AXUIElementCreateSystemWide();
        if raw.is_null() {
            return None;
        }
        let system = Element::from(CFType::wrap_under_create_rule(raw))?;
        let app = Element::from(system.attr("AXFocusedApplication")?)?;
        if AXUIElementGetPid(app.0.as_CFTypeRef(), &mut pid) != 0 {
            return None;
        }
        Some((
            pid.try_into().ok()?,
            Element::from(app.attr("AXFocusedWindow")?)?,
        ))
    }
}

fn snapshot() -> ObservedEnvironment {
    let until = Instant::now() + Duration::from_millis(320);
    let mut obs = ObservedEnvironment::degraded();
    let options =
        window::kCGWindowListOptionOnScreenOnly | window::kCGWindowListExcludeDesktopElements;
    let Some(list) =
        window::create_window_list(options, 0).and_then(window::create_description_from_array)
    else {
        return obs;
    };
    obs.windows = list
        .iter()
        .filter_map(|d| window_info(&d))
        .take(32)
        .collect();
    if obs.windows.is_empty() {
        return obs;
    }
    obs.provenance = Provenance::HostNative;
    let Some((pid, root)) = focused_window() else {
        return obs;
    };
    let title = root.label("AXTitle");
    let mut matches = obs
        .windows
        .iter()
        .enumerate()
        .filter(|(_, w)| w.pid == Some(pid));
    let Some((first, _)) = matches.next() else {
        return obs;
    };
    let idx = title
        .and_then(|s| {
            obs.windows
                .iter()
                .position(|w| w.pid == Some(pid) && w.title == s)
        })
        .unwrap_or(first);
    let win = &mut obs.windows[idx];
    win.focused = true;
    obs.active_app = Some(win.app_id.clone());
    obs.focused_window_id = Some(win.id.clone());
    let mut queue = VecDeque::from([(root, None)]);
    while let Some((element, parent_id)) = queue.pop_front() {
        if Instant::now() >= until || obs.nodes.len() >= 96 {
            break;
        }
        let Some(role) = element.label("AXRole") else {
            continue;
        };
        let id = format!("{}:{}", win.id, obs.nodes.len());
        let name = element
            .label("AXTitle")
            .or_else(|| element.label("AXDescription"))
            .unwrap_or_default();
        obs.nodes.push(SemanticNode {
            id: id.clone(),
            window_id: win.id.clone(),
            role,
            name,
            value: None,
            bounds: None,
            focused: element.flag("AXFocused"),
            enabled: element.flag("AXEnabled"),
            actions: Vec::new(),
            parent_id,
        });
        if let Some(children) = element
            .attr("AXChildren")
            .and_then(|v| v.downcast::<CFArray>())
        {
            for raw in children
                .iter()
                .take(32.min(96 - obs.nodes.len() - queue.len()))
            {
                // SAFETY: AXChildren contains borrowed CF objects held by the array.
                // Retain before queueing since the array is released after this loop.
                if !raw.is_null()
                    && let Some(child) = Element::from(unsafe { CFType::wrap_under_get_rule(*raw) })
                {
                    queue.push_back((child, Some(id.clone())));
                }
            }
        }
    }
    if !obs.nodes.is_empty() {
        obs.provenance = Provenance::Accessibility
    }
    obs
}
