// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! IndexedDB autosave. Long sessions carry thousands of queue frames, so browser autosave uses
//! IndexedDB rather than the small synchronous localStorage quota.

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::Uint8Array;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{IdbDatabase, IdbObjectStore, IdbRequest, IdbTransactionMode, Window};

const DB_NAME: &str = "boswars-web";
const DB_VERSION: u32 = 1;
const STORE_NAME: &str = "sessions";
const AUTOSAVE_KEY: &str = "autosave";

fn open_database<F>(window: &Window, on_open: F)
where
    F: FnOnce(Option<IdbDatabase>) + 'static,
{
    let callback = Rc::new(RefCell::new(Some(on_open)));
    let finish = move |db: Option<IdbDatabase>| {
        if let Some(callback) = callback.borrow_mut().take() {
            callback(db);
        }
    };
    let fail = Rc::new(RefCell::new(Some(finish)));
    let fail_for_error = fail.clone();
    let finish_error = move || {
        if let Some(f) = fail_for_error.borrow_mut().take() {
            f(None);
        }
    };

    let Some(factory) = window.indexed_db().ok().flatten() else {
        finish_error();
        return;
    };
    let Ok(open) = factory.open_with_u32(DB_NAME, DB_VERSION) else {
        finish_error();
        return;
    };

    let open_for_upgrade = open.clone();
    let upgrade = Closure::once(Box::new(move |_event: web_sys::Event| {
        let Some(request) = open_for_upgrade.dyn_ref::<IdbRequest>() else {
            return;
        };
        let Ok(value) = request.result() else { return };
        let Ok(db) = value.dyn_into::<IdbDatabase>() else { return };
        let _ = db.create_object_store(STORE_NAME);
    }) as Box<dyn FnOnce(web_sys::Event)>);
    open.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    upgrade.forget();

    let open_for_success = open.clone();
    let fail_for_success = fail.clone();
    let success = Closure::once_into_js(Box::new(move |_event: web_sys::Event| {
        let Some(f) = fail_for_success.borrow_mut().take() else { return };
        let db = open_for_success
            .dyn_ref::<IdbRequest>()
            .and_then(|request| request.result().ok())
            .and_then(|value| value.dyn_into::<IdbDatabase>().ok());
        f(db);
    }));
    open.set_onsuccess(Some(success.unchecked_ref()));

    let fail_for_error = fail.clone();
    let error = Closure::once_into_js(Box::new(move |_event: web_sys::Event| {
        if let Some(f) = fail_for_error.borrow_mut().take() {
            f(None);
        }
    }));
    open.set_onerror(Some(error.unchecked_ref()));
}

fn object_store(db: &IdbDatabase, mode: IdbTransactionMode) -> Option<IdbObjectStore> {
    db.transaction_with_str_and_mode(STORE_NAME, mode)
        .ok()
        .and_then(|tx| tx.object_store(STORE_NAME).ok())
}

pub fn load_autosave<F>(window: &Window, on_loaded: F)
where
    F: FnOnce(Option<Vec<u8>>) + 'static,
{
    let loaded = Rc::new(RefCell::new(Some(on_loaded)));
    open_database(window, move |db| {
        let done = loaded.clone();
        let Some(db) = db else {
            if let Some(f) = done.borrow_mut().take() {
                f(None);
            }
            return;
        };
        let Some(store) = object_store(&db, IdbTransactionMode::Readonly) else {
            if let Some(f) = done.borrow_mut().take() {
                f(None);
            }
            return;
        };
        let Ok(request) = store.get(&JsValue::from_str(AUTOSAVE_KEY)) else {
            if let Some(f) = done.borrow_mut().take() {
                f(None);
            }
            return;
        };
        let request_for_success = request.clone();
        let done_for_success = done.clone();
        let success = Closure::once_into_js(Box::new(move |_event: web_sys::Event| {
            let Some(f) = done_for_success.borrow_mut().take() else { return };
            let bytes = request_for_success
                .result()
                .ok()
                .filter(|v| !v.is_null() && !v.is_undefined())
                .map(|v| Uint8Array::new(&v).to_vec());
            f(bytes);
        }));
        request.set_onsuccess(Some(success.unchecked_ref()));
        let done_for_error = done;
        let error = Closure::once_into_js(Box::new(move |_event: web_sys::Event| {
            if let Some(f) = done_for_error.borrow_mut().take() {
                f(None);
            }
        }));
        request.set_onerror(Some(error.unchecked_ref()));
    });
}

pub fn store_autosave(window: &Window, bytes: &[u8]) {
    let bytes = bytes.to_vec();
    open_database(window, move |db| {
        let Some(db) = db else {
            web_sys::console::warn_1(&JsValue::from_str(
                "BosWars: IndexedDB is unavailable; autosave skipped.",
            ));
            return;
        };
        let Some(store) = object_store(&db, IdbTransactionMode::Readwrite) else {
            return;
        };
        let value: JsValue = Uint8Array::from(bytes.as_slice()).into();
        let Ok(request) = store.put_with_key(&value, &JsValue::from_str(AUTOSAVE_KEY)) else {
            return;
        };
        let error = Closure::once_into_js(Box::new(move |_event: web_sys::Event| {
            web_sys::console::warn_1(&JsValue::from_str("BosWars: IndexedDB autosave failed."));
        }));
        request.set_onerror(Some(error.unchecked_ref()));
    });
}
