#[cfg(windows)]
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
	println!("cargo:rerun-if-changed=../../assets/brand/vac/derived/vac-app-icon.ico");
	#[cfg(windows)]
	{
		let ico = std::path::Path::new("../../assets/brand/vac/derived/vac-app-icon.ico");
		if ico.is_file() {
			let mut res = winres::WindowsResource::new();
			res.set_icon(ico.to_str().expect("utf8 icon path"));
			res.set("ProductName", "U.N. Connect");
			res.set("FileDescription", "U.N. Connect Native Desktop Console");
			res.set("CompanyName", "USAGI.NETWORK");
			// ダイアログとメニューは共通コントロール v6 の関数を使う。指定がないと起動時に失敗する環境がある。
			res.set_manifest(MANIFEST);
			res.compile().expect("embed the icon and the manifest");
		}
	}
}
