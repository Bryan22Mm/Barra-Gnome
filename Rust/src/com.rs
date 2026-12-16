//! Automatización COM por IDispatch (ADO para Windows Search, WMI para el brillo), como comtypes en Python.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoGetObject, CoInitializeEx, CoTaskMemFree, DISPATCH_FLAGS, DISPATCH_METHOD,
    DISPATCH_PROPERTYGET, DISPPARAMS, IDispatch,
};
use windows::Win32::System::Variant::{
    VARIANT, VT_BSTR, VT_DATE, VT_DISPATCH, VT_I4, VariantClear, VariantToBoolean, VariantToInt64,
    VariantToStringAlloc,
};
use windows::core::{BSTR, GUID, HSTRING, PCWSTR, w};

pub(crate) fn var_str(s: &str) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        (*v.Anonymous.Anonymous).vt = VT_BSTR;
        (*v.Anonymous.Anonymous).Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
    }
    v
}

pub(crate) fn var_i4(i: i32) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        (*v.Anonymous.Anonymous).vt = VT_I4;
        (*v.Anonymous.Anonymous).Anonymous.lVal = i;
    }
    v
}

pub(crate) struct Var(VARIANT);

impl Drop for Var {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}

impl Var {
    pub(crate) fn dispatch(&self) -> Option<IDispatch> {
        unsafe {
            if self.0.Anonymous.Anonymous.vt != VT_DISPATCH {
                return None;
            }
            (*self.0.Anonymous.Anonymous.Anonymous.pdispVal).clone()
        }
    }

    pub(crate) fn string(&self) -> String {
        unsafe {
            match VariantToStringAlloc(&self.0) {
                Ok(p) => {
                    let s = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as *const c_void));
                    s
                }
                Err(_) => String::new(),
            }
        }
    }

    pub(crate) fn int(&self) -> Option<i64> {
        unsafe {
            let vt = self.0.Anonymous.Anonymous.vt.0;
            if vt == 14 {
                // VT_DECIMAL (así llega System.Size)
                let d = &self.0.Anonymous.decVal;
                let (lo, hi, scale) = (d.Anonymous2.Lo64, d.Hi32, d.Anonymous1.Anonymous.scale.min(28));
                let v = ((hi as u128) << 64 | lo as u128) / 10u128.pow(scale as u32);
                return Some(v.min(i64::MAX as u128) as i64);
            }
            if vt == 21 {
                // VT_UI8
                return Some(self.0.Anonymous.Anonymous.Anonymous.ullVal.min(i64::MAX as u64) as i64);
            }
            VariantToInt64(&self.0).ok()
        }
    }

    pub(crate) fn date(&self) -> Option<f64> {
        unsafe { (self.0.Anonymous.Anonymous.vt == VT_DATE).then(|| self.0.Anonymous.Anonymous.Anonymous.date) }
    }

    pub(crate) fn truth(&self) -> bool {
        unsafe { VariantToBoolean(&self.0).map(|b| b.as_bool()).unwrap_or(true) }
    }
}

pub(crate) fn invoke(d: &IDispatch, name: &str, flags: DISPATCH_FLAGS, mut args: Vec<VARIANT>) -> windows::core::Result<Var> {
    let wname = HSTRING::from(name);
    let names = [PCWSTR(wname.as_ptr())];
    let mut id = 0i32;
    unsafe {
        d.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0x0400, &mut id)?;
        args.reverse(); // IDispatch recibe los argumentos al revés
        let params = DISPPARAMS { rgvarg: args.as_mut_ptr(), cArgs: args.len() as u32, ..Default::default() };
        let mut out = VARIANT::default();
        let r = d.Invoke(id, &GUID::zeroed(), 0x0400, flags, &params, Some(&mut out), None, None);
        for a in args.iter_mut() {
            let _ = VariantClear(a);
        }
        r?;
        Ok(Var(out))
    }
}

pub(crate) fn get(d: &IDispatch, name: &str) -> windows::core::Result<Var> {
    invoke(d, name, DISPATCH_PROPERTYGET, vec![])
}

pub(crate) fn call(d: &IDispatch, name: &str, args: Vec<VARIANT>) -> windows::core::Result<Var> {
    invoke(d, name, DISPATCH_METHOD, args)
}


// ---------------------------------------------------------------- brillo de la pantalla (WMI)
fn wmi() -> Option<IDispatch> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoGetObject::<_, IDispatch>(w!("winmgmts:\\\\.\\root\\wmi"), None).ok()
    }
}

fn instances(class: &str) -> Vec<IDispatch> {
    let Some(w) = wmi() else { return vec![] };
    let Some(set) = call(&w, "ExecQuery", vec![var_str(&format!("SELECT * FROM {class}"))]).ok().and_then(|v| v.dispatch())
    else { return vec![] };
    let n = get(&set, "Count").ok().and_then(|v| v.int()).unwrap_or(0);
    (0..n as i32).filter_map(|i| call(&set, "ItemIndex", vec![var_i4(i)]).ok()?.dispatch()).collect()
}

/// 0-100, o None si la pantalla no lo permite (monitores externos). Tarda: llamar fuera de la interfaz.
pub fn brightness() -> Option<u32> {
    let o = instances("WmiMonitorBrightness").into_iter().next()?;
    get(&o, "CurrentBrightness").ok()?.int().map(|v| v.clamp(0, 100) as u32)
}

static TARGET: AtomicI32 = AtomicI32::new(-1);
static BUSY: AtomicBool = AtomicBool::new(false);

/// Cambia el brillo en otro hilo; si llegan muchos valores seguidos, solo se aplica el último.
pub fn set_brightness(pct: u32) {
    TARGET.store(pct.min(100) as i32, SeqCst);
    if BUSY.swap(true, SeqCst) {
        return;
    }
    crate::spawn("brillo", || {
        loop {
            let v = TARGET.swap(-1, SeqCst);
            if v < 0 {
                break;
            }
            for o in instances("WmiMonitorBrightnessMethods") {
                let _ = call(&o, "WmiSetBrightness", vec![var_i4(0), var_i4(v)]);
            }
        }
        BUSY.store(false, SeqCst);
        if TARGET.load(SeqCst) >= 0 {
            set_brightness(TARGET.load(SeqCst) as u32);
        }
    });
}
