//! Read-only hardware telemetry adapter compatible with `victus-thermal-rs` vendor DLLs:
//! - `ThermalInterop.dll` (AMD ADLX GPU core & hotspot temps)
//! - `libryzenadj.dll` (Ryzen SMU Tctl temp, socket power, STAPM, skin temps)
//!
//! Uses direct Win32 `LoadLibraryExW` / `GetProcAddress` / `FreeLibrary` with zero extra crates
//! (and zero `dlltool` dependency on `x86_64-pc-windows-gnu`).
//! Strictly read-only: NO power-limit or clock write symbols are loaded or called.

#[derive(Debug, Clone, Default)]
pub struct ThermalSample {
    pub gpu_core_c: Option<f64>,
    pub gpu_hotspot_c: Option<f64>,
    pub cpu_tctl_c: Option<f64>,
    pub socket_power_w: Option<f64>,
    pub stapm_value_w: Option<f64>,
    pub apu_skin_temp_c: Option<f64>,
    pub dgpu_skin_temp_c: Option<f64>,
}

#[cfg(windows)]
mod imp {
    use super::ThermalSample;
    use std::ffi::{c_char, c_void, OsStr};
    use std::os::raw::c_int;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(lp_lib_file_name: *const u16, h_file: *mut c_void, dw_flags: u32)
            -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    struct WinDll {
        handle: *mut c_void,
    }

    unsafe impl Send for WinDll {}

    impl WinDll {
        fn load_altered(path: &Path) -> Result<Self, String> {
            let wide: Vec<u16> = OsStr::new(path)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let handle =
                unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(format!("LoadLibraryExW failed (win32 err {err})"));
            }
            Ok(Self { handle })
        }

        fn sym(&self, name_nul: &[u8]) -> Option<*mut c_void> {
            let p = unsafe { GetProcAddress(self.handle, name_nul.as_ptr() as *const c_char) };
            if p.is_null() {
                None
            } else {
                Some(p)
            }
        }
    }

    impl Drop for WinDll {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    let _ = FreeLibrary(self.handle);
                }
            }
        }
    }

    type FnAdlxInit = unsafe extern "C" fn() -> bool;
    type FnAdlxCleanup = unsafe extern "C" fn();
    type FnAdlxGetTemp = unsafe extern "C" fn() -> f64;

    type FnRyzenInit = unsafe extern "C" fn() -> *mut c_void;
    type FnRyzenCleanup = unsafe extern "C" fn(*mut c_void);
    type FnRyzenInitTable = unsafe extern "C" fn(*mut c_void) -> c_int;
    type FnRyzenRefresh = unsafe extern "C" fn(*mut c_void) -> c_int;
    type FnRyzenGetF32 = unsafe extern "C" fn(*mut c_void) -> f32;

    struct AdlxReader {
        _dll: WinDll,
        fn_cleanup: FnAdlxCleanup,
        fn_core: FnAdlxGetTemp,
        fn_hotspot: FnAdlxGetTemp,
    }

    unsafe impl Send for AdlxReader {}

    impl AdlxReader {
        fn load(dir: &Path) -> Result<Self, String> {
            let dll_path = dir.join("ThermalInterop.dll");
            if !dll_path.exists() {
                return Err(format!("missing {}", dll_path.display()));
            }
            let dll = WinDll::load_altered(&dll_path)?;
            let init: FnAdlxInit = unsafe {
                std::mem::transmute(dll.sym(b"InitADLX\0").ok_or("InitADLX missing")?)
            };
            let fn_cleanup: FnAdlxCleanup = unsafe {
                std::mem::transmute(dll.sym(b"CleanupADLX\0").ok_or("CleanupADLX missing")?)
            };
            let fn_core: FnAdlxGetTemp = unsafe {
                std::mem::transmute(dll.sym(b"GetGPUCoreTemp\0").ok_or("GetGPUCoreTemp missing")?)
            };
            let fn_hotspot: FnAdlxGetTemp = unsafe {
                std::mem::transmute(
                    dll.sym(b"GetGPUHotspotTemp\0")
                        .ok_or("GetGPUHotspotTemp missing")?,
                )
            };
            if !unsafe { init() } {
                return Err("InitADLX returned false".to_string());
            }
            Ok(Self {
                _dll: dll,
                fn_cleanup,
                fn_core,
                fn_hotspot,
            })
        }

        fn read(&mut self) -> (Option<f64>, Option<f64>) {
            let core = Some(unsafe { (self.fn_core)() })
                .filter(|v| v.is_finite() && *v > 0.0 && *v < 150.0);
            let hotspot = Some(unsafe { (self.fn_hotspot)() })
                .filter(|v| v.is_finite() && *v > 0.0 && *v < 150.0);
            (core, hotspot)
        }
    }

    impl Drop for AdlxReader {
        fn drop(&mut self) {
            unsafe { (self.fn_cleanup)() };
        }
    }

    struct RyzenReader {
        _dll: WinDll,
        handle: *mut c_void,
        fn_cleanup: FnRyzenCleanup,
        fn_refresh: Option<FnRyzenRefresh>,
        get_tctl: Option<FnRyzenGetF32>,
        get_socket_w: Option<FnRyzenGetF32>,
        get_stapm_w: Option<FnRyzenGetF32>,
        get_apu_skin: Option<FnRyzenGetF32>,
        get_dgpu_skin: Option<FnRyzenGetF32>,
    }

    unsafe impl Send for RyzenReader {}

    impl RyzenReader {
        fn load(dir: &Path) -> Result<Self, String> {
            if !dir.join("WinRing0x64.sys").exists() {
                return Err("WinRing0x64.sys missing".to_string());
            }
            let dll_path = dir.join("libryzenadj.dll");
            if !dll_path.exists() {
                return Err(format!("missing {}", dll_path.display()));
            }
            let dll = WinDll::load_altered(&dll_path)?;
            let init: FnRyzenInit = unsafe {
                std::mem::transmute(
                    dll.sym(b"init_ryzenadj\0")
                        .ok_or("init_ryzenadj missing")?,
                )
            };
            let fn_cleanup: FnRyzenCleanup = unsafe {
                std::mem::transmute(
                    dll.sym(b"cleanup_ryzenadj\0")
                        .ok_or("cleanup_ryzenadj missing")?,
                )
            };
            let fn_init_table: Option<FnRyzenInitTable> =
                dll.sym(b"init_table\0").map(|p| unsafe { std::mem::transmute(p) });
            let fn_refresh: Option<FnRyzenRefresh> =
                dll.sym(b"refresh_table\0").map(|p| unsafe { std::mem::transmute(p) });
            let opt_get = |name: &[u8]| -> Option<FnRyzenGetF32> {
                dll.sym(name).map(|p| unsafe { std::mem::transmute(p) })
            };
            let get_tctl = opt_get(b"get_tctl_temp_value\0");
            let get_socket_w = opt_get(b"get_socket_power\0");
            let get_stapm_w = opt_get(b"get_stapm_value\0");
            let get_apu_skin = opt_get(b"get_apu_skin_temp_value\0");
            let get_dgpu_skin = opt_get(b"get_dgpu_skin_temp_value\0");

            let handle = unsafe { init() };
            if handle.is_null() {
                return Err("init_ryzenadj returned NULL (not Admin or WinRing0 blocked)".into());
            }
            if let Some(init_table) = fn_init_table {
                let _ = unsafe { init_table(handle) };
            }

            Ok(Self {
                _dll: dll,
                handle,
                fn_cleanup,
                fn_refresh,
                get_tctl,
                get_socket_w,
                get_stapm_w,
                get_apu_skin,
                get_dgpu_skin,
            })
        }

        fn read_metric(f: Option<FnRyzenGetF32>, handle: *mut c_void, max_valid: f64) -> Option<f64> {
            let func = f?;
            let val = unsafe { func(handle) } as f64;
            if val.is_finite() && val > 0.0 && val < max_valid {
                Some(val)
            } else {
                None
            }
        }

        fn read(&mut self, sample: &mut ThermalSample) {
            if let Some(refresh) = self.fn_refresh {
                if unsafe { refresh(self.handle) } != 0 {
                    return;
                }
            }
            sample.cpu_tctl_c = Self::read_metric(self.get_tctl, self.handle, 140.0);
            sample.socket_power_w = Self::read_metric(self.get_socket_w, self.handle, 250.0);
            sample.stapm_value_w = Self::read_metric(self.get_stapm_w, self.handle, 250.0);
            sample.apu_skin_temp_c = Self::read_metric(self.get_apu_skin, self.handle, 120.0);
            sample.dgpu_skin_temp_c = Self::read_metric(self.get_dgpu_skin, self.handle, 120.0);
        }
    }

    impl Drop for RyzenReader {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe { (self.fn_cleanup)(self.handle) };
            }
        }
    }

    pub struct VictusTelemetry {
        adlx: Option<AdlxReader>,
        ryzen: Option<RyzenReader>,
        pub status: String,
    }

    impl VictusTelemetry {
        pub fn load(dll_dir: Option<&Path>) -> Self {
            let Some(dir) = dll_dir else {
                return Self {
                    adlx: None,
                    ryzen: None,
                    status: "disabled".to_string(),
                };
            };
            if !dir.exists() {
                return Self {
                    adlx: None,
                    ryzen: None,
                    status: format!("dll dir not found: {}", dir.display()),
                };
            }

            let mut parts = Vec::new();
            let adlx = match AdlxReader::load(dir) {
                Ok(r) => {
                    parts.push("ADLX:ok".to_string());
                    Some(r)
                }
                Err(e) => {
                    parts.push(format!("ADLX:off ({e})"));
                    None
                }
            };
            let ryzen = match RyzenReader::load(dir) {
                Ok(r) => {
                    parts.push("RyzenAdj:ok".to_string());
                    Some(r)
                }
                Err(e) => {
                    parts.push(format!("RyzenAdj:off ({e})"));
                    None
                }
            };

            Self {
                adlx,
                ryzen,
                status: parts.join(" | "),
            }
        }

        pub fn has_any_sensor(&self) -> bool {
            self.adlx.is_some() || self.ryzen.is_some()
        }

        pub fn read(&mut self) -> ThermalSample {
            let mut sample = ThermalSample::default();
            if let Some(adlx) = &mut self.adlx {
                let (core, hotspot) = adlx.read();
                sample.gpu_core_c = core;
                sample.gpu_hotspot_c = hotspot;
            }
            if let Some(ryzen) = &mut self.ryzen {
                ryzen.read(&mut sample);
            }
            sample
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ThermalSample;
    use std::path::Path;

    pub struct VictusTelemetry {
        pub status: String,
    }

    impl VictusTelemetry {
        pub fn load(_dll_dir: Option<&Path>) -> Self {
            Self {
                status: "unavailable (Windows only)".to_string(),
            }
        }

        pub fn has_any_sensor(&self) -> bool {
            false
        }

        pub fn read(&mut self) -> ThermalSample {
            ThermalSample::default()
        }
    }
}

pub use imp::VictusTelemetry;
