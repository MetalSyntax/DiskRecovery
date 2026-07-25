use serde::Deserialize;

/// Información relevante de un disco físico ("whole disk") tal como la
/// reporta `diskutil info -plist <id>`. Todos los campos son opcionales /
/// con default porque distintas versiones de macOS omiten algunas claves.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DiskInfo {
    #[serde(rename = "DeviceIdentifier", default)]
    pub identifier: String,

    #[serde(rename = "MediaName", default)]
    pub media_name: String,

    #[serde(rename = "Size", default)]
    pub size_bytes: u64,

    #[serde(rename = "BusProtocol", default)]
    pub bus_protocol: String,

    #[serde(rename = "Internal", default)]
    pub internal: bool,

    #[serde(rename = "RemovableMedia", default)]
    pub removable: bool,

    #[serde(rename = "Content", default)]
    pub content: String,

    #[serde(rename = "WholeDisk", default = "default_true")]
    pub whole_disk: bool,

    #[serde(rename = "WritableMedia", default = "default_true")]
    pub writable: bool,

    #[serde(rename = "SolidState", default)]
    pub solid_state: bool,

    #[serde(rename = "SMARTStatus", alias = "SmartStatus", default)]
    pub smart_status: String,

    #[serde(rename = "ParentWholeDisk", default)]
    pub parent_whole_disk: String,
}

fn default_true() -> bool {
    true
}

/// Estructura mínima de `diskutil list -plist` — solo nos interesa la
/// lista de identificadores de discos completos ("whole disks").
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiskListPlist {
    #[serde(rename = "WholeDisks", default)]
    pub whole_disks: Vec<String>,
}

/// Tamaño legible en GB (base 10, que es lo que anuncian los fabricantes,
/// ej. "320 GB") a partir de bytes.
pub fn human_size_gb(bytes: u64) -> f64 {
    bytes as f64 / 1_000_000_000.0
}

/// Heurística para detectar si un disco es "el Toshiba de 320GB" que el
/// usuario describe: fabricante Toshiba y tamaño cercano a 320,000,000,000
/// bytes (con margen porque los fabricantes redondean distinto a macOS).
pub fn looks_like_target_toshiba(disk: &DiskInfo) -> bool {
    let is_toshiba = disk.media_name.to_uppercase().contains("TOSHIBA");
    let gb = human_size_gb(disk.size_bytes);
    let close_to_320 = (300.0..=340.0).contains(&gb);
    is_toshiba && close_to_320
}

pub fn parse_disk_list(plist_bytes: &[u8]) -> Result<DiskListPlist, plist::Error> {
    plist::from_bytes(plist_bytes)
}

pub fn parse_disk_info(plist_bytes: &[u8]) -> Result<DiskInfo, plist::Error> {
    plist::from_bytes(plist_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST_PLIST_FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>AllDisks</key>
    <array>
        <string>disk0</string>
        <string>disk0s1</string>
        <string>disk4</string>
    </array>
    <key>WholeDisks</key>
    <array>
        <string>disk0</string>
        <string>disk4</string>
    </array>
</dict>
</plist>"#;

    fn toshiba_info_fixture(size_bytes: u64) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>DeviceIdentifier</key>
    <string>disk4</string>
    <key>MediaName</key>
    <string>TOSHIBA MQ01ABD032</string>
    <key>Size</key>
    <integer>{size_bytes}</integer>
    <key>BusProtocol</key>
    <string>USB</string>
    <key>Internal</key>
    <false/>
    <key>RemovableMedia</key>
    <false/>
    <key>Content</key>
    <string></string>
    <key>WholeDisk</key>
    <true/>
    <key>WritableMedia</key>
    <true/>
    <key>SolidState</key>
    <false/>
    <key>SMARTStatus</key>
    <string>Not Supported</string>
    <key>ParentWholeDisk</key>
    <string>disk4</string>
</dict>
</plist>"#
        )
    }

    #[test]
    fn parses_whole_disks_from_list_plist() {
        let parsed = parse_disk_list(LIST_PLIST_FIXTURE.as_bytes()).unwrap();
        assert_eq!(parsed.whole_disks, vec!["disk0", "disk4"]);
    }

    #[test]
    fn parses_disk_info_fields() {
        let fixture = toshiba_info_fixture(320_072_933_376);
        let info = parse_disk_info(fixture.as_bytes()).unwrap();
        assert_eq!(info.identifier, "disk4");
        assert_eq!(info.media_name, "TOSHIBA MQ01ABD032");
        assert_eq!(info.size_bytes, 320_072_933_376);
        assert_eq!(info.bus_protocol, "USB");
        assert!(!info.internal);
        assert!(info.writable);
    }

    #[test]
    fn detects_target_toshiba_disk_by_name_and_size() {
        let fixture = toshiba_info_fixture(320_072_933_376);
        let info = parse_disk_info(fixture.as_bytes()).unwrap();
        assert!(looks_like_target_toshiba(&info));
    }

    #[test]
    fn rejects_toshiba_with_wrong_size() {
        let fixture = toshiba_info_fixture(1_000_000_000_000); // 1TB, no es el disco buscado
        let info = parse_disk_info(fixture.as_bytes()).unwrap();
        assert!(!looks_like_target_toshiba(&info));
    }

    #[test]
    fn rejects_non_toshiba_disk_of_same_size() {
        let mut info = parse_disk_info(toshiba_info_fixture(320_072_933_376).as_bytes()).unwrap();
        info.media_name = "WD Elements 320GB".to_string();
        assert!(!looks_like_target_toshiba(&info));
    }

    #[test]
    fn human_size_gb_matches_marketing_size() {
        // Los fabricantes anuncian 320GB en base 10, no en GiB.
        let gb = human_size_gb(320_072_933_376);
        assert!((gb - 320.07).abs() < 0.1);
    }
}
