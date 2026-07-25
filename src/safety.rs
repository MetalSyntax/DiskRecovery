use crate::disk::DiskInfo;

/// Un disco está protegido si es (o contiene) el disco de arranque del
/// sistema. Nunca debe ofrecerse como destino de formateo/wipe.
pub fn is_protected_disk(identifier: &str, boot_disk_identifier: &str) -> bool {
    !boot_disk_identifier.is_empty() && identifier == boot_disk_identifier
}

pub fn filter_selectable_disks(disks: &[DiskInfo], boot_disk_identifier: &str) -> Vec<DiskInfo> {
    disks
        .iter()
        .filter(|d| !is_protected_disk(&d.identifier, boot_disk_identifier))
        .cloned()
        .collect()
}

/// La confirmación exige teclear exactamente el identificador del disco
/// (ej. "disk4"), no una simple "y/n", para reducir el riesgo de borrar
/// el disco equivocado por error de un solo tecleo.
pub fn confirmation_matches(input: &str, identifier: &str) -> bool {
    input.trim() == identifier
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::DiskInfo;

    fn disk(identifier: &str) -> DiskInfo {
        DiskInfo {
            identifier: identifier.to_string(),
            media_name: "TOSHIBA MQ01ABD032".to_string(),
            size_bytes: 320_072_933_376,
            bus_protocol: "USB".to_string(),
            internal: false,
            removable: false,
            content: String::new(),
            whole_disk: true,
            writable: true,
            solid_state: false,
            smart_status: "Not Supported".to_string(),
            parent_whole_disk: identifier.to_string(),
        }
    }

    #[test]
    fn boot_disk_is_protected() {
        assert!(is_protected_disk("disk0", "disk0"));
    }

    #[test]
    fn non_boot_disk_is_not_protected() {
        assert!(!is_protected_disk("disk4", "disk0"));
    }

    #[test]
    fn empty_boot_disk_protects_nothing() {
        // Si no pudimos determinar el disco de arranque, no bloqueamos por
        // comparación contra cadena vacía (evita falsos positivos).
        assert!(!is_protected_disk("", ""));
    }

    #[test]
    fn filter_removes_only_boot_disk() {
        let disks = vec![disk("disk0"), disk("disk4")];
        let filtered = filter_selectable_disks(&disks, "disk0");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].identifier, "disk4");
    }

    #[test]
    fn confirmation_requires_exact_identifier() {
        assert!(confirmation_matches("disk4", "disk4"));
        assert!(!confirmation_matches("disk04", "disk4"));
        assert!(!confirmation_matches("DISK4", "disk4"));
        assert!(!confirmation_matches("", "disk4"));
    }

    #[test]
    fn confirmation_trims_whitespace_but_not_case() {
        assert!(confirmation_matches("  disk4  ", "disk4"));
    }
}
