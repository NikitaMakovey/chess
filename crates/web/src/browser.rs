//! Small browser helpers (wasm only at run time): randomness, the clock,
//! today's date, file download, `localStorage`, the page URL and the
//! clipboard.

use wasm_bindgen::{JsCast, JsValue};

/// A random `u64` from `Math.random()` (seeds the engine; not for crypto).
pub fn random_u64() -> u64 {
    let half = || (js_sys::Math::random() * f64::from(u32::MAX)) as u64;
    (half() << 32) | half()
}

/// A fair coin flip.
pub fn coin() -> bool {
    js_sys::Math::random() < 0.5
}

/// Milliseconds since the epoch (`Date.now()`), for pacing Watch mode.
pub fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// Today's local date as `(year, month 1..=12, day)`.
pub fn today() -> (u32, u32, u32) {
    let d = js_sys::Date::new_0();
    (d.get_full_year(), d.get_month() + 1, d.get_date())
}

/// Offers `text` as a file download named `filename`.
pub fn download(filename: &str, mime: &str, text: &str) -> Result<(), JsValue> {
    let parts = js_sys::Array::of1(&JsValue::from_str(text));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let document = leptos::prelude::document();
    let anchor: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    anchor.set_href(&url);
    anchor.set_download(filename);
    anchor.click();
    web_sys::Url::revoke_object_url(&url)
}

/// `localStorage`, if the browser allows it (it may not, e.g. with
/// storage disabled).
fn local_storage() -> Option<web_sys::Storage> {
    leptos::prelude::window().local_storage().ok().flatten()
}

/// The value saved under `key`, if any.
pub fn load(key: &str) -> Option<String> {
    local_storage()?.get_item(key).ok().flatten()
}

/// Saves `value` under `key` (silently does nothing if storage is
/// unavailable or full: saving is a convenience).
pub fn save(key: &str, value: &str) {
    if let Some(s) = local_storage() {
        let _ = s.set_item(key, value);
    }
}

/// Removes `key`.
pub fn forget(key: &str) {
    if let Some(s) = local_storage() {
        let _ = s.remove_item(key);
    }
}

/// The page's query string and fragment (`location.search`,
/// `location.hash`, each with its `?`/`#`, or empty).
pub fn url_parts() -> (String, String) {
    let location = leptos::prelude::window().location();
    (
        location.search().unwrap_or_default(),
        location.hash().unwrap_or_default(),
    )
}

/// The page URL without query and fragment (origin and path), the base
/// of share links; it keeps the site's sub-path (e.g. `/chess/`).
pub fn page_base() -> String {
    let location = leptos::prelude::window().location();
    format!(
        "{}{}",
        location.origin().unwrap_or_default(),
        location.pathname().unwrap_or_default()
    )
}

/// Drops the query and fragment from the address bar without reloading
/// or adding a history entry (after the app has read them).
pub fn clear_url() {
    let window = leptos::prelude::window();
    let path = window.location().pathname().unwrap_or_default();
    if let Ok(history) = window.history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
    }
}

/// Copies `text` with the Clipboard API; `Err` if the API is missing
/// (insecure context) or the browser refuses.
pub async fn copy_text(text: &str) -> Result<(), JsValue> {
    let navigator = leptos::prelude::window().navigator();
    let clipboard = js_sys::Reflect::get(&navigator, &JsValue::from_str("clipboard"))?;
    if clipboard.is_undefined() || clipboard.is_null() {
        return Err(JsValue::from_str("no Clipboard API"));
    }
    let promise = navigator.clipboard().write_text(text);
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map(|_| ())
}
