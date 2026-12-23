//! DNS fallback only for the Roblox thumbnail CDN, active while requested.

use super::*;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::sync::Condvar;
use windows_sys::Win32::NetworkManagement::Dns::*;
use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

const CDN: &str = "tr.rbxcdn.com";
const HOSTS_MARKER: &str = "TgWsZapret Roblox CDN";
const OPEN_DNS: [Ipv4Addr; 2] = [
    Ipv4Addr::new(208, 67, 222, 222),
    Ipv4Addr::new(208, 67, 220, 220),
];
const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

pub(crate) fn diagnose_images() -> [String; 3] {
    let dns = match (CDN, 443).to_socket_addrs() {
        Ok(mut addresses) => addresses
            .next()
            .map(|address| address.ip().to_string())
            .unwrap_or_else(|| translate("нет адреса")),
        Err(_) => translate("нет адреса"),
    };
    let client = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout(Duration::from_secs(6))
        .redirects(0)
        .try_proxy_from_env(false)
        .build();
    let https = match client.head(&format!("https://{CDN}/")).call() {
        Ok(response) => format!("HTTP {}", response.status()),
        Err(ureq::Error::Status(code, _)) => format!("HTTP {code}"),
        Err(_) => translate("соединение не установлено"),
    };
    [
        format!("DNS {CDN}: {dns}"),
        format!("HTTPS {CDN}: {https}"),
        format!(
            "{}: {}",
            translate("Загрузка картинки Roblox"),
            check_sample_image(&client)
        ),
    ]
}

fn check_sample_image(client: &ureq::Agent) -> String {
    let api = "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds=1&size=48x48&format=Png&isCircular=false";
    let url = client
        .get(api)
        .call()
        .ok()
        .and_then(|response| {
            serde_json::from_reader::<_, serde_json::Value>(response.into_reader().take(65_536))
                .ok()
        })
        .and_then(|json| json["data"][0]["imageUrl"].as_str().map(str::to_owned));
    let Some(url) = url.filter(|url| url.starts_with("https://tr.rbxcdn.com/")) else {
        return translate("API миниатюр не вернул ссылку на CDN");
    };
    match client.get(&url).call() {
        Ok(response) => {
            let image = response
                .header("Content-Type")
                .is_some_and(|kind| kind.starts_with("image/"));
            let mut first_byte = [0];
            if image && response.into_reader().read_exact(&mut first_byte).is_ok() {
                translate("изображение получено")
            } else {
                translate("CDN не вернул изображение")
            }
        }
        Err(ureq::Error::Status(code, _)) => format!("HTTP {code}"),
        Err(_) => translate("соединение не установлено"),
    }
}

struct DnsFallback {
    active: bool,
    generation: u64,
}

static FALLBACK: Mutex<DnsFallback> = Mutex::new(DnsFallback {
    active: false,
    generation: 0,
});
static FALLBACK_CHANGED: Condvar = Condvar::new();

pub(crate) fn start_dns_fallback() {
    let mut state = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    if state.active || !gui().cfg.roblox_dns {
        return;
    }
    state.active = true;
    let generation = state.generation;
    thread::spawn(move || {
        let mut last_error = None;
        loop {
            let address = resolve_cdn();
            let mut state = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
            let error = address.and_then(update_hosts).err();
            if let Some(message) = &error
                && last_error.as_ref() != Some(message)
            {
                log(&format!("Roblox CDN: {message}"));
            }
            last_error = error;
            (state, _) = FALLBACK_CHANGED
                .wait_timeout_while(state, REFRESH_INTERVAL, |state| {
                    state.generation == generation
                })
                .unwrap_or_else(|e| e.into_inner());
            if state.generation != generation {
                return;
            }
        }
    });
}

pub(crate) fn stop_dns_fallback() {
    let mut state = FALLBACK.lock().unwrap_or_else(|e| e.into_inner());
    state.active = false;
    state.generation = state.generation.wrapping_add(1);
    FALLBACK_CHANGED.notify_all();
    if let Err(message) = update_hosts(None) {
        log(&format!("Roblox CDN: {message}"));
    }
}

fn resolve_cdn() -> Result<Option<Ipv4Addr>, String> {
    if query_records(CDN, None).is_ok_and(|(addresses, _)| !addresses.is_empty()) {
        return Ok(None);
    }
    verified_open_dns_address().map(Some)
}

fn verified_open_dns_address() -> Result<Ipv4Addr, String> {
    let addresses = OPEN_DNS
        .into_iter()
        .find_map(|server| {
            query_open_dns(server)
                .ok()
                .filter(|addresses| !addresses.is_empty())
        })
        .ok_or_else(|| format!("OpenDNS не вернул IPv4 для {CDN}"))?;

    // Проверяем сертификат для имени CDN перед записью адреса, полученного из DNS.
    for address in addresses {
        let client = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .redirects(0)
            .try_proxy_from_env(false)
            .resolver(move |_: &str| Ok(vec![SocketAddr::from((address, 443))]))
            .build();
        let result = client.head(&format!("https://{CDN}/")).call();
        if matches!(result, Ok(_) | Err(ureq::Error::Status(_, _))) {
            return Ok(address);
        }
    }
    Err(format!("не удалось проверить HTTPS для {CDN}"))
}

fn query_open_dns(server: Ipv4Addr) -> Result<Vec<Ipv4Addr>, i32> {
    let mut name = CDN.to_owned();
    for _ in 0..8 {
        let (addresses, alias) = query_records(&name, Some(server))?;
        if !addresses.is_empty() {
            return Ok(addresses);
        }
        let Some(alias) = alias else {
            break;
        };
        name = alias;
    }
    Ok(Vec::new())
}

fn query_records(
    name: &str,
    server: Option<Ipv4Addr>,
) -> Result<(Vec<Ipv4Addr>, Option<String>), i32> {
    use windows_sys::Win32::Networking::WinSock::{AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN};
    let mut server_list: DNS_ADDR_ARRAY = unsafe { std::mem::zeroed() };
    if let Some(ip) = server {
        let socket = SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    S_addr: u32::from_ne_bytes(ip.octets()),
                },
            },
            sin_zero: [0; 8],
        };
        server_list.MaxCount = 1;
        server_list.AddrCount = 1;
        unsafe {
            std::ptr::copy_nonoverlapping(
                (&socket as *const SOCKADDR_IN).cast::<u8>(),
                server_list.AddrArray[0].MaxSa.as_mut_ptr().cast(),
                size_of::<SOCKADDR_IN>(),
            );
        }
    }
    let name = wide(name);
    let options = DNS_QUERY_BYPASS_CACHE
        | DNS_QUERY_NO_HOSTS_FILE
        | DNS_QUERY_NO_MULTICAST
        | DNS_QUERY_TREAT_AS_FQDN;
    let query = DNS_QUERY_REQUEST {
        Version: DNS_QUERY_REQUEST_VERSION1,
        QueryName: name.as_ptr(),
        QueryType: DNS_TYPE_A,
        QueryOptions: u64::from(
            options
                | if server.is_some() {
                    DNS_QUERY_WIRE_ONLY | DNS_QUERY_USE_TCP_ONLY
                } else {
                    0
                },
        ),
        pDnsServerList: if server.is_some() {
            &mut server_list
        } else {
            null_mut()
        },
        InterfaceIndex: 0,
        pQueryCompletionCallback: None,
        pQueryContext: null_mut(),
    };
    let mut result: DNS_QUERY_RESULT = unsafe { std::mem::zeroed() };
    result.Version = DNS_QUERY_RESULTS_VERSION1;
    let mut addresses = Vec::new();
    let mut alias = None;
    unsafe {
        let status = DnsQueryEx(&query, &mut result, null_mut());
        if status == 0 && result.QueryStatus == 0 {
            let mut record = result.pQueryRecords.cast::<DNS_RECORDW>();
            while let Some(entry) = record.as_ref() {
                if entry.wType == DNS_TYPE_A && entry.wDataLength == 4 {
                    let ip = Ipv4Addr::from(entry.Data.A.IpAddress.to_ne_bytes());
                    if !ip.is_unspecified()
                        && !ip.is_loopback()
                        && !ip.is_private()
                        && !ip.is_link_local()
                        && !ip.is_multicast()
                        && !ip.is_broadcast()
                    {
                        addresses.push(ip);
                    }
                } else if entry.wType == DNS_TYPE_CNAME {
                    let target = entry.Data.CNAME.pNameHost;
                    if !target.is_null() {
                        let len = (0..256).find(|&index| *target.add(index) == 0);
                        if let Some(len) = len.filter(|&len| len != 0) {
                            alias = Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                                target, len,
                            )));
                        }
                    }
                }
                record = entry.pNext;
            }
        }
        if !result.pQueryRecords.is_null() {
            DnsFree(result.pQueryRecords.cast(), DnsFreeRecordList);
        }
        if status != 0 {
            return Err(status);
        }
        if result.QueryStatus != 0 {
            return Err(result.QueryStatus);
        }
    }
    Ok((addresses, alias))
}

fn hosts_with_cdn(original: &[u8], address: Option<Ipv4Addr>) -> Vec<u8> {
    let bom = b"\xEF\xBB\xBF";
    let (prefix, content) = match original.strip_prefix(bom) {
        Some(content) => (bom.as_slice(), content),
        None => (b"".as_slice(), original),
    };
    let mut updated = Vec::with_capacity(original.len() + 80);
    updated.extend_from_slice(prefix);
    let mut custom_entry = false;
    for line in content.split_inclusive(|&byte| byte == b'\n') {
        let mut parts = line.splitn(2, |&byte| byte == b'#');
        let entry = parts.next().unwrap_or_default();
        let comment = parts.next().unwrap_or_default().trim_ascii();
        let mut fields = entry
            .split(|b| b.is_ascii_whitespace())
            .filter(|field| !field.is_empty());
        let _ip = fields.next();
        let first_name = fields
            .next()
            .unwrap_or_default()
            .eq_ignore_ascii_case(CDN.as_bytes());
        if first_name && comment == HOSTS_MARKER.as_bytes() && fields.clone().next().is_none() {
            continue;
        }
        custom_entry |= first_name || fields.any(|name| name.eq_ignore_ascii_case(CDN.as_bytes()));
        updated.extend_from_slice(line);
    }
    if let Some(ip) = address.filter(|_| !custom_entry) {
        updated.splice(
            prefix.len()..prefix.len(),
            format!("{ip} {CDN} # {HOSTS_MARKER}\r\n").bytes(),
        );
    }
    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_entry_is_idempotent_and_reversible() {
        let original = b"\xEF\xBB\xBF# User comment\r\n127.0.0.1 localhost";
        let address = Some(Ipv4Addr::new(192, 0, 2, 1));
        let updated = hosts_with_cdn(original, address);
        assert_ne!(updated, original);
        assert_eq!(hosts_with_cdn(&updated, address), updated);
        assert_eq!(hosts_with_cdn(&updated, None), original);

        let custom = b"192.0.2.2 another.example TR.RBXCDN.COM # user entry\r\n";
        assert_eq!(hosts_with_cdn(custom, address), custom);
    }

    #[test]
    #[ignore = "queries OpenDNS and Roblox from the current network"]
    fn cdn_resolves_and_accepts_https() {
        verified_open_dns_address().expect("Roblox CDN HTTPS");
    }
}

fn update_hosts(address: Option<Ipv4Addr>) -> Result<(), String> {
    let mut system_dir = [0u16; 260];
    let len =
        unsafe { GetSystemWindowsDirectoryW(system_dir.as_mut_ptr(), system_dir.len() as u32) }
            as usize;
    if len == 0 || len >= system_dir.len() {
        return Err("не найдена папка Windows".into());
    }
    let hosts = PathBuf::from(std::ffi::OsString::from_wide(&system_dir[..len]))
        .join(r"System32\drivers\etc\hosts");
    let original = fs::read(&hosts).map_err(|e| format!("чтение hosts: {e}"))?;
    if original.starts_with(&[0xFF, 0xFE]) || original.starts_with(&[0xFE, 0xFF]) {
        return Err("файл hosts сохранён в UTF-16".into());
    }
    let updated = hosts_with_cdn(&original, address);
    if updated == original {
        return Ok(());
    }
    let temp = hosts.with_extension(format!("tgwszapret-{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|e| format!("подготовка hosts: {e}"))?;
    let result = (|| {
        file.write_all(&updated)?;
        file.sync_all()?;
        drop(file);
        if fs::read(&hosts)? != original {
            return Err(io::Error::other("файл hosts изменился во время записи"));
        }
        let wide_path = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let ok = unsafe {
            ReplaceFileW(
                wide_path(&hosts).as_ptr(),
                wide_path(&temp).as_ptr(),
                null(),
                0,
                null(),
                null(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(format!("запись hosts: {error}"));
    }
    log(if address.is_some() {
        "Roblox CDN: обновлён адрес в hosts"
    } else {
        "Roblox CDN: запись удалена из hosts"
    });
    Ok(())
}
