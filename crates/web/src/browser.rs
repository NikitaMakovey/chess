//! Small browser helpers (wasm only at run time): randomness, the clock,
//! today's date and file download.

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
