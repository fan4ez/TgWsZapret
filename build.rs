use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Многоразмерная иконка (16–256 px) лежит в assets/icon.ico
        let ico_path = Path::new("assets").join("icon.ico");

        let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
        let manifest_version = format!("{version}.0");

        let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="@VERSION@" processorArchitecture="*" name="fan4ez.TgWsZapret" type="win32"/>
  <description>TGWS + Zapret Launcher</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#
        .replace("@VERSION@", &manifest_version);

        let mut res = winres::WindowsResource::new();
        if ico_path.is_file() {
            if let Some(ico_str) = ico_path.to_str() {
                res.set_icon(ico_str);
            }
        } else {
            println!("cargo:warning=assets/icon.ico не найден — exe будет собран без иконки");
        }
        res.set_manifest(&manifest);
        // Полные сведения о файле (вкладка «Подробно» в свойствах exe) — их отсутствие повышает риск ложных срабатываний
        res.set("ProductName", "TGWS + Zapret Launcher");
        res.set("FileDescription", "TGWS + Zapret Launcher");
        res.set("InternalName", "tgwszapret");
        res.set("OriginalFilename", "tgwszapret.exe");
        res.set("CompanyName", "fan4ez231");
        res.set("LegalCopyright", "Copyright (c) 2026 fan4ez231");
        if let Err(err) = res.compile() {
            eprintln!("winres warning: {err}");
        }
    }
}
