//! What the logs say about this device and its network connection, so a log
//! explains itself: processor, graphics chips, memory, screens; Ethernet or
//! Wi-Fi, how fast, and how strong the signal is.
//!
//! Hardware facts only. Never read, let alone written down: the computer's or
//! the user's name, the Wi-Fi network's name, addresses, serial numbers.

/// The network connection in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// "Ethernet", "Wi-Fi" or "mobile data".
    pub kind: &'static str,
    /// The adapter's model name, where known.
    pub adapter: String,
    /// The adapter's own speed (not the internet line's), in Mbit/s; 0 when
    /// not known.
    pub mbits: u64,
    /// Wi-Fi signal in dBm: about -50 is strong, -80 is weak.
    pub signal: Option<i32>,
}

impl Connection {
    /// "Wi-Fi, 866 Mbit/s, signal -58 dBm (strong), <adapter>".
    #[must_use]
    pub fn text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = self.kind.to_owned();
        if self.mbits > 0 {
            let _ = write!(out, ", {} Mbit/s", self.mbits);
        }
        if let Some(dbm) = self.signal {
            let how = match dbm {
                -60.. => "strong",
                -70..=-61 => "fair",
                _ => "weak",
            };
            let _ = write!(out, ", signal {dbm} dBm ({how})");
        }
        if !self.adapter.is_empty() {
            let _ = write!(out, ", {}", self.adapter);
        }
        out
    }

    /// Different enough from `before` for a new line in the log. (Wi-Fi's
    /// speed and signal move a little all the time.)
    #[must_use]
    pub fn differs_from(&self, before: &Self) -> bool {
        let speed = |c: &Self| c.mbits.max(1);
        let (a, b) = (speed(self), speed(before));
        self.kind != before.kind
            || self.adapter != before.adapter
            || a.max(b) > a.min(b) * 3 / 2
            || match (self.signal, before.signal) {
                (Some(a), Some(b)) => a.abs_diff(b) >= 6,
                (a, b) => a.is_some() != b.is_some(),
            }
    }
}

/// Lines like "processor: …" about this device; what can't be read is left
/// out.
#[must_use]
pub fn about() -> Vec<String> {
    let mut lines = Vec::new();
    let mut add = |what: &str, value: Option<String>| {
        if let Some(v) = value.filter(|v| !v.trim().is_empty()) {
            lines.push(format!("{what}: {}", v.trim()));
        }
    };
    add("system", os::system());
    let threads = std::thread::available_parallelism().map_or(0, usize::from);
    add(
        "processor",
        os::processor().map(|p| format!("{} ({threads} threads)", p.trim())),
    );
    add("memory", os::memory_mb().map(gigabytes));
    add("graphics", os::graphics());
    add("screens", os::screens());
    lines
}

/// The connection to the outside in use now; `None` when it can't be read.
#[must_use]
pub fn connection() -> Option<Connection> {
    os::connection()
}

/// Memory as sold: a "4 GB" computer reports a little less.
fn gigabytes(mb: u64) -> String {
    format!("{} GB", mb.div_ceil(1024))
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod os {
    use core::ffi::c_void;

    use windows::core::{s, w, GUID, PCWSTR};
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, HANDLE};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW,
        DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE, ENUM_CURRENT_SETTINGS,
    };
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::NetworkManagement::WiFi::{
        wlan_interface_state_connected, wlan_intf_opcode_rssi, WLAN_INTERFACE_INFO_LIST,
    };
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    use super::Connection;

    fn text(wide: &[u16]) -> String {
        let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end]).trim().to_owned()
    }

    fn registry_text(key: PCWSTR, value: PCWSTR) -> Option<String> {
        let mut buf = [0u16; 256];
        let mut bytes = u32::try_from(core::mem::size_of_val(&buf)).ok()?;
        // SAFETY: `key` and `value` are string literals; `buf` is writable for
        // `bytes` bytes and both live through the call.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast::<c_void>()),
                Some(&mut bytes),
            )
        };
        (rc == ERROR_SUCCESS).then(|| text(&buf))
    }

    fn registry_number(key: PCWSTR, value: PCWSTR) -> Option<u32> {
        let mut number = 0u32;
        let mut bytes = 4u32;
        // SAFETY: as above, with a 4-byte number to write to.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                value,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut number).cast::<c_void>()),
                Some(&mut bytes),
            )
        };
        (rc == ERROR_SUCCESS).then_some(number)
    }

    pub(super) fn system() -> Option<String> {
        let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let build: u32 = registry_text(key, w!("CurrentBuildNumber"))?.parse().ok()?;
        // (The product name in the registry still says 10 on Windows 11.)
        let name = if build >= 22_000 { "11" } else { "10" };
        let version = registry_text(key, w!("DisplayVersion")).unwrap_or_default();
        let update = registry_number(key, w!("UBR")).unwrap_or(0);
        Some(format!("Windows {name} {version} (build {build}.{update})"))
    }

    pub(super) fn processor() -> Option<String> {
        registry_text(
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
        )
    }

    pub(super) fn memory_mb() -> Option<u64> {
        let mut m = MEMORYSTATUSEX {
            dwLength: u32::try_from(core::mem::size_of::<MEMORYSTATUSEX>()).ok()?,
            ..Default::default()
        };
        // SAFETY: `m` is a valid struct with its size filled in.
        unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
        Some(m.ullTotalPhys / (1024 * 1024))
    }

    pub(super) fn graphics() -> Option<String> {
        // SAFETY: plain COM calls; every object is released when dropped.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
        let mut names: Vec<String> = Vec::new();
        for i in 0..8 {
            // SAFETY: as above.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
                break;
            };
            // SAFETY: as above.
            let Ok(d) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            #[allow(clippy::cast_sign_loss)]
            let software = d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            let name = text(&d.Description);
            if !software && !names.contains(&name) {
                names.push(name);
            }
        }
        (!names.is_empty()).then(|| names.join("; "))
    }

    pub(super) fn screens() -> Option<String> {
        let mut screens = Vec::new();
        for i in 0..16 {
            let mut dev = DISPLAY_DEVICEW {
                cb: u32::try_from(core::mem::size_of::<DISPLAY_DEVICEW>()).ok()?,
                ..Default::default()
            };
            // SAFETY: `dev` is a valid struct with its size filled in.
            if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut dev, 0) }.as_bool() {
                break;
            }
            if !dev.StateFlags.contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) {
                continue;
            }
            let mut mode = DEVMODEW {
                dmSize: u16::try_from(core::mem::size_of::<DEVMODEW>()).ok()?,
                ..Default::default()
            };
            // SAFETY: the device name is zero-terminated and `mode` is a valid
            // struct with its size filled in; both live through the call.
            let known = unsafe {
                EnumDisplaySettingsW(
                    PCWSTR(dev.DeviceName.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut mode,
                )
            };
            if known.as_bool() {
                let main = if dev.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE) {
                    " (main)"
                } else {
                    ""
                };
                screens.push(format!(
                    "{}x{} at {} Hz{main}",
                    mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency
                ));
            }
        }
        (!screens.is_empty()).then(|| screens.join("; "))
    }

    /// Interface types (IANA): Ethernet, Wi-Fi and mobile data.
    fn kind(if_type: u32) -> Option<&'static str> {
        match if_type {
            6 => Some("Ethernet"),
            71 => Some("Wi-Fi"),
            243 | 244 => Some("mobile data"),
            // Tunnels (a private network's own adapter) and the like.
            _ => None,
        }
    }

    pub(super) fn connection() -> Option<Connection> {
        let flags = GAA_FLAG_INCLUDE_GATEWAYS
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        let mut bytes = 32 * 1024u32;
        let mut buf: Vec<u64> = Vec::new();
        let mut read = false;
        for _ in 0..3 {
            // (u64: the list must be aligned for its pointers.)
            buf = vec![0u64; bytes as usize / 8 + 1];
            // SAFETY: `buf` has at least `bytes` bytes, aligned to 8.
            let rc = unsafe {
                GetAdaptersAddresses(
                    0,
                    flags,
                    None,
                    Some(buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()),
                    &mut bytes,
                )
            };
            if rc == ERROR_BUFFER_OVERFLOW.0 {
                continue;
            }
            read = rc == ERROR_SUCCESS.0;
            break;
        }
        if !read {
            return None;
        }
        let mut best: Option<(u32, Connection)> = None;
        let mut next = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !next.is_null() {
            // SAFETY: Windows filled `buf` with a list whose pointers lead
            // into the same buffer, which lives until the end.
            let a = unsafe { &*next };
            next = a.Next;
            let Some(kind) = kind(a.IfType) else { continue };
            if a.OperStatus != IfOperStatusUp || a.FirstGatewayAddress.is_null() {
                continue;
            }
            // Windows uses the lowest metric first.
            if best.as_ref().is_some_and(|b| b.0 <= a.Ipv4Metric) {
                continue;
            }
            let adapter = if a.Description.is_null() {
                String::new()
            } else {
                // SAFETY: a zero-terminated string in the same buffer.
                unsafe { a.Description.to_string() }.unwrap_or_default()
            };
            let mbits = match a.TransmitLinkSpeed {
                u64::MAX => 0,
                bits => bits / 1_000_000,
            };
            best = Some((
                a.Ipv4Metric,
                Connection {
                    kind,
                    adapter,
                    mbits,
                    signal: None,
                },
            ));
        }
        let (_, mut c) = best?;
        if c.kind == "Wi-Fi" {
            c.signal = wifi_signal();
        }
        Some(c)
    }

    type OpenHandle = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
    type CloseHandle = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
    type EnumInterfaces =
        unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32;
    type QueryInterface = unsafe extern "system" fn(
        HANDLE,
        *const GUID,
        i32,
        *const c_void,
        *mut u32,
        *mut *mut c_void,
        *mut i32,
    ) -> u32;
    type FreeMemory = unsafe extern "system" fn(*const c_void);

    /// The signal of the connected Wi-Fi adapter. Asks for the signal alone:
    /// the call that also gives the network's name needs (and asks for) the
    /// location permission, which this app has no use for.
    ///
    /// The library is loaded when needed: Windows Server and some slimmed-down
    /// versions don't have it, and the app must start there all the same.
    fn wifi_signal() -> Option<i32> {
        // SAFETY: loads Windows' own library from the system folder only. The
        // function types below are those of wlanapi.h. Every list or value
        // Windows hands out is only read while valid and then freed, and the
        // handle is closed on every way out.
        unsafe {
            let lib = LoadLibraryExW(w!("wlanapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let open: OpenHandle = core::mem::transmute(GetProcAddress(lib, s!("WlanOpenHandle"))?);
            let close: CloseHandle =
                core::mem::transmute(GetProcAddress(lib, s!("WlanCloseHandle"))?);
            let list: EnumInterfaces =
                core::mem::transmute(GetProcAddress(lib, s!("WlanEnumInterfaces"))?);
            let query: QueryInterface =
                core::mem::transmute(GetProcAddress(lib, s!("WlanQueryInterface"))?);
            let free: FreeMemory = core::mem::transmute(GetProcAddress(lib, s!("WlanFreeMemory"))?);

            let (mut version, mut handle) = (0u32, HANDLE::default());
            if open(2, core::ptr::null(), &mut version, &mut handle) != 0 {
                return None;
            }
            let mut signal = None;
            let mut found: *mut WLAN_INTERFACE_INFO_LIST = core::ptr::null_mut();
            if list(handle, core::ptr::null(), &mut found) == 0 && !found.is_null() {
                let first = (&raw const (*found).InterfaceInfo)
                    .cast::<windows::Win32::NetworkManagement::WiFi::WLAN_INTERFACE_INFO>();
                for i in 0..(*found).dwNumberOfItems as usize {
                    let one = &*first.add(i);
                    if one.isState != wlan_interface_state_connected {
                        continue;
                    }
                    let (mut size, mut data) = (0u32, core::ptr::null_mut::<c_void>());
                    let rc = query(
                        handle,
                        &one.InterfaceGuid,
                        wlan_intf_opcode_rssi.0,
                        core::ptr::null(),
                        &mut size,
                        &mut data,
                        core::ptr::null_mut(),
                    );
                    if rc == 0 && !data.is_null() {
                        if size >= 4 {
                            signal = Some(data.cast::<i32>().read_unaligned());
                        }
                        free(data);
                    }
                    if signal.is_some() {
                        break;
                    }
                }
                free(found.cast::<c_void>());
            }
            let _ = close(handle, core::ptr::null());
            signal.filter(|dbm| (-120..0).contains(dbm))
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::Connection;

    fn read(path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    /// The value after `name` in a "name : value" file.
    fn field(path: &str, name: &str) -> Option<String> {
        read(path)?.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            (n.trim() == name).then(|| v.trim().to_owned())
        })
    }

    /// One of Android's public properties (model and version only).
    #[cfg(target_os = "android")]
    fn property(name: &str) -> Option<String> {
        let out = std::process::Command::new("/system/bin/getprop")
            .arg(name)
            .output()
            .ok()?;
        let v = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        (!v.is_empty()).then_some(v)
    }

    #[cfg(target_os = "android")]
    pub(super) fn system() -> Option<String> {
        Some(format!(
            "Android {} on {} {}",
            property("ro.build.version.release")?,
            property("ro.product.manufacturer").unwrap_or_default(),
            property("ro.product.model").unwrap_or_default(),
        ))
    }

    #[cfg(target_os = "android")]
    pub(super) fn processor() -> Option<String> {
        property("ro.soc.model").or_else(|| property("ro.board.platform"))
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn system() -> Option<String> {
        read("/etc/os-release")?.lines().find_map(|l| {
            l.strip_prefix("PRETTY_NAME=")
                .map(|v| v.trim_matches('"').to_owned())
        })
    }

    #[cfg(not(target_os = "android"))]
    pub(super) fn processor() -> Option<String> {
        field("/proc/cpuinfo", "model name")
    }

    pub(super) fn memory_mb() -> Option<u64> {
        let kb = field("/proc/meminfo", "MemTotal")?;
        kb.split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
            .map(|k| k / 1024)
    }

    pub(super) const fn graphics() -> Option<String> {
        None
    }

    pub(super) const fn screens() -> Option<String> {
        None
    }

    /// Linux. (Android keeps this from apps: nothing found there.)
    pub(super) fn connection() -> Option<Connection> {
        // The interface of the default route.
        let routes = read("/proc/net/route")?;
        let name = routes.lines().skip(1).find_map(|l| {
            let mut parts = l.split_whitespace();
            let name = parts.next()?;
            (parts.next()? == "00000000").then(|| name.to_owned())
        })?;
        let folder = format!("/sys/class/net/{name}");
        let wifi = std::path::Path::new(&folder).join("wireless").exists();
        let mbits = read(&format!("{folder}/speed"))
            .and_then(|s| s.trim().parse::<i64>().ok())
            .and_then(|s| u64::try_from(s).ok())
            .unwrap_or(0);
        let signal = read("/proc/net/wireless").and_then(|t| {
            t.lines().find_map(|l| {
                let (n, values) = l.split_once(':')?;
                (n.trim() == name).then_some(())?;
                #[allow(clippy::cast_possible_truncation)]
                values
                    .split_whitespace()
                    .nth(2)?
                    .parse::<f32>()
                    .ok()
                    .map(|v| v as i32)
            })
        });
        Some(Connection {
            kind: if wifi { "Wi-Fi" } else { "Ethernet" },
            adapter: String::new(),
            mbits,
            signal: signal.filter(|dbm| (-120..0).contains(dbm)),
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn wifi(mbits: u64, signal: i32) -> Connection {
        Connection {
            kind: "Wi-Fi",
            adapter: "Some Wi-Fi 6 card".to_owned(),
            mbits,
            signal: Some(signal),
        }
    }

    #[test]
    fn the_connection_reads_well() {
        assert_eq!(
            wifi(866, -58).text(),
            "Wi-Fi, 866 Mbit/s, signal -58 dBm (strong), Some Wi-Fi 6 card"
        );
        assert!(wifi(866, -65).text().contains("(fair)"));
        assert!(wifi(866, -82).text().contains("(weak)"));
        let cable = Connection {
            kind: "Ethernet",
            adapter: String::new(),
            mbits: 0,
            signal: None,
        };
        assert_eq!(cable.text(), "Ethernet");
    }

    #[test]
    fn only_real_changes_count() {
        let before = wifi(866, -58);
        assert!(!before.differs_from(&before));
        assert!(!wifi(780, -61).differs_from(&before));
        assert!(wifi(866, -70).differs_from(&before));
        assert!(wifi(300, -58).differs_from(&before));
        let mut gone = before.clone();
        gone.signal = None;
        assert!(gone.differs_from(&before));
    }

    #[test]
    fn this_device_is_described() {
        // Whatever the test machine is, these can be read everywhere.
        let about = about();
        for what in ["system: ", "memory: "] {
            assert!(about.iter().any(|l| l.starts_with(what)), "{about:?}");
        }
        assert_eq!(gigabytes(3_900), "4 GB");
        assert_eq!(gigabytes(32_600), "32 GB");
        // Must not fail, whatever there is.
        let _ = connection();
    }
}
